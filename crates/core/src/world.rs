//! The work loop: state built from events, and the effects each event asks for.
//! [`World::apply`] takes one event, changes the state and returns what the daemon
//! must do. Nothing here reads a clock, a file or the network.

use std::collections::{BTreeMap, BTreeSet};

use crate::activity::Activity;
use crate::brief;
use crate::effect::Effect;
use crate::event::{Event, Verdict};
use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};
use crate::launch::{Launch, Program};
use crate::model::Decision;
use crate::model::{
    Addresses, Agent, AgentState, Area, CheckState, ClosedPull, DecisionKind, Escalation, Folder,
    FolderKind, Group, INVESTIGATE_EVERY, Investigation, Issue, Outcome, PointState, Project,
    Reading, Review, Role, Rule, RuleState, Stage, Step,
};
use crate::placement::Unlisted;
use crate::settings::{self, FILE, Scope, Value};
use crate::stream::Stream;
use crate::tests_changed::TestReport;
use crate::view::StateWord;

/// What [`World::missing`] finds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// The agents to start.
    pub start: Vec<Effect>,
    /// Issues it gave up starting agents for, in a line each.
    pub given_up: Vec<String>,
    /// Pending messages whose last eligible session is no longer available.
    pub undeliverable: Vec<Event>,
}

/// The machine an agent runs on when its project has no work folder.
pub const LOCAL: &str = "local";

/// How many agents of one role whose programs were lost one issue may wait on,
/// for each start the `starts` setting allows, before [`World::missing`] gives
/// up on it. Lost programs do not use up `starts`.
pub const LOST_PER_START: u64 = 3;

/// How soon after its start, in milliseconds, an agent that resumed a lost
/// agent's session may itself be lost for its session to be started fresh
/// rather than resumed again.
pub const RESUME_LOST_WITHIN_MS: u64 = 5 * 60 * 1000;

/// The review rounds an issue gets before its arbiter rules, for the events
/// before [`Event::LoopRulesChanged`].
pub const OLD_REVIEW_ROUNDS: u64 = 3;

/// The points a Fix ruling of `reason` sends `i`'s author: each point of the
/// last block the ruling upholds, with the ruling's line; the whole reason when
/// it rules no point by number.
fn upheld_points(i: &Issue, reason: &str) -> Vec<String> {
    let rulings = crate::model::point_rulings(reason);
    if rulings.is_empty() {
        return vec![reason.to_string()];
    }
    let points: Option<&[String]> = i
        .active_review()
        .map(|r| r.block_points.as_slice())
        .filter(|p| !p.is_empty())
        .or_else(|| {
            i.reviews
                .iter()
                .rev()
                .find(|r| r.blocks())
                .map(|b| b.points.as_slice())
        });
    rulings
        .into_iter()
        .filter(|r| r.upheld)
        .map(
            |r| match points.and_then(|b| b.get(r.point.wrapping_sub(1))) {
                Some(point) => format!("{point}\nUpheld: {}", r.why),
                None => format!("Upheld: {}", r.why),
            },
        )
        .collect()
}

/// What a world counts so the ids it hands out are never handed out twice.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Counters {
    /// How many agents of each role it has started.
    #[serde(default)]
    pub agents: BTreeMap<Role, u64>,
    /// The highest decision number made.
    #[serde(default)]
    pub last_decision: u64,
    /// The last acceptance number assigned to a client write.
    #[serde(default)]
    pub writes: u64,
    /// Whether [`Event::LoopRulesChanged`] has been applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub one_round: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub issue_flows: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub after_merge_stages: bool,
    /// Whether [`Event::StageModelsKept`] has been applied.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stage_models_kept: bool,
    /// The review rounds each scope was given before [`Event::LoopRulesChanged`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub old_rounds: Vec<(Scope, u64)>,
    /// The name of the machine older objects call `local`
    /// ([`crate::Event::LocalNamed`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local: Option<MachineId>,
}

impl World {
    /// Whether `a` is open work, which a store loads, and the status text and
    /// the view list: every agent but one that has ended on a done issue.
    pub fn open_agent(&self, a: &crate::model::Agent) -> bool {
        a.state != crate::model::AgentState::Ended || !self.done(a.issue.as_ref())
    }

    /// Whether `issue` names a done issue.
    pub fn done(&self, issue: Option<&IssueId>) -> bool {
        issue
            .and_then(|i| self.issues.get(i))
            .is_some_and(|i| i.stage == Stage::Done)
    }

    /// Whether a review's Block goes to the arbiter and a Fix ruling merges once
    /// CI passes ([`Event::LoopRulesChanged`]).
    pub fn one_round(&self) -> bool {
        self.counters.one_round
    }

    /// The review rounds `issue` gets before its arbiter rules, before
    /// [`Event::LoopRulesChanged`]: the nearest level's value, else
    /// [`OLD_REVIEW_ROUNDS`].
    pub(crate) fn old_review_rounds(&self, issue: &IssueId) -> u64 {
        self.chain(&Scope::Task(issue.clone()))
            .into_iter()
            .find_map(|(_, at)| {
                self.counters
                    .old_rounds
                    .iter()
                    .find(|(s, _)| *s == at)
                    .map(|(_, n)| *n)
            })
            .unwrap_or(OLD_REVIEW_ROUNDS)
    }

    /// Keeps or drops the review rounds an older log gives `scope`, as a
    /// setting read by no role that only a person sets.
    fn old_rounds_set(
        &mut self,
        scope: &Scope,
        role: Option<Role>,
        by: &str,
        value: Option<&Value>,
    ) {
        if self.counters.one_round
            || role.is_some()
            || (matches!(scope, Scope::Task(_)) && settings::is_agent(by))
        {
            return;
        }
        self.counters.old_rounds.retain(|(s, _)| s != scope);
        if let Some(Value::Number(n)) = value {
            self.counters.old_rounds.push((scope.clone(), *n));
        }
    }

    /// The number the next decision takes.
    pub fn next_decision(&self) -> u64 {
        let held = self.decisions.keys().next_back().map_or(0, |d| d.0);
        self.decision_number(held.max(self.counters.last_decision) + 1)
    }
}

/// Everything the loop knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct World {
    /// The notices each stream's claimant keeps ([`crate::notice`]).
    pub notices: BTreeMap<crate::Stream, crate::notice::Owned>,
    pub tidy: BTreeMap<crate::Stream, crate::tidy::Ledger>,
    pub history: BTreeMap<crate::history::Key, crate::history::Record>,
    pub gathered: BTreeMap<(IssueId, String), crate::prompt::Gather>,
    pub reads_issue_branches: bool,
    pub branch_holds: BTreeMap<(FolderId, IssueId), crate::model::BranchHold>,
    /// Agent IDs held until settlement, with the launch slot for active checks.
    pub checking: BTreeMap<AgentId, Option<(crate::admission::Key, Option<u32>)>>,
    /// Local paths for text status, indexed by the safe problem keys.
    pub unheld_paths: BTreeMap<String, std::path::PathBuf>,
    pub readiness_waits: Vec<crate::admission::ReadinessWait>,
    pub summaries: crate::summary::Summaries,
    pub plans: crate::plans::Index,
    pub personal_schedules: crate::schedule::Personal,
    pub schedule_runs: BTreeMap<(ProjectId, u64), crate::schedule_run::Execution>,
    /// The comment each schedule keeps on each issue and pull request it reported on.
    pub schedule_reports:
        BTreeMap<crate::schedule_report::ReportKey, crate::schedule_report::Delivery>,
    pub schedule_queues: BTreeMap<ProjectId, crate::schedule::Queue>,
    pub schedule_plans: BTreeMap<ProjectId, crate::schedule::Plan>,
    pub schedule_zones: crate::schedule::Resolved,
    /// The warm session of each session stage ([`crate::warm`]).
    pub warm: BTreeMap<crate::warm::Key, crate::warm::Warm>,
    /// The warm sessions in [`World::warm`] that agents of an issue could not fork.
    pub fork_failures: BTreeMap<IssueId, Vec<crate::warm::ForkFailure>>,
    /// The log's id, once the log has one.
    pub log: Option<String>,
    /// Projects by id.
    pub projects: BTreeMap<ProjectId, Project>,
    pub tracker_asks: BTreeMap<ProjectId, u64>,
    /// When each project's tracker has to be read again, at the earliest, for a schedule that
    /// waits. Put in by the host and not built from events.
    pub reads_wanted: BTreeMap<ProjectId, u64>,
    /// Project observations that reconcile channel and read changes.
    pub repository_feeds: BTreeMap<ProjectId, crate::repository_change::Feed>,
    /// Merge commands indexed from the projects' stage files.
    pub merge_commands: BTreeMap<ProjectId, crate::flow::Run>,
    /// Areas by id.
    pub areas: BTreeMap<ProjectId, Area>,
    /// Issues by id.
    pub issues: BTreeMap<IssueId, Issue>,
    /// Groups by id.
    pub groups: BTreeMap<GroupId, Group>,
    /// Agents by id.
    pub agents: BTreeMap<AgentId, Agent>,
    /// Work folders by id.
    pub folders: BTreeMap<FolderId, Folder>,
    /// Decisions by id.
    pub decisions: BTreeMap<DecisionId, Decision>,
    /// Rules proposed from overturned decisions, by id.
    pub rules: BTreeMap<RuleId, Rule>,
    /// Experiments, by id ([`crate::experiment`]).
    pub experiments: BTreeMap<crate::ids::ExperimentId, crate::experiment::Experiment>,
    /// Each group's investigation: the one running, else its last.
    pub investigations: BTreeMap<GroupId, Investigation>,
    /// Settings by level, role and key (`docs/settings.md`).
    pub settings: BTreeMap<crate::settings::Key, crate::settings::Entry>,
    /// Revisions of local settings, including removed settings.
    pub setting_revisions: BTreeMap<crate::settings::Key, u64>,
    /// Revisions reserved for repository objects by accepted writes.
    pub mirror_revisions: BTreeMap<crate::version::MirrorKey, u64>,
    /// The latest editable state observed by the mirror part, when checking a request.
    pub mirror_marks: BTreeMap<crate::version::MirrorKey, String>,
    /// The `model.<runtime>` an older log's last plain `model` at each scope and
    /// role was bound to, so its next plain change there takes that value away
    /// after the global runtime has changed. Built from the log as it replays.
    pub plain_models: BTreeMap<(Scope, Option<Role>), String>,
    /// What each project's own `.temet-work/config.toml` said at the head of its
    /// default branch, as last read ([`Event::ProjectFileRead`]).
    pub project_files: BTreeMap<ProjectId, crate::files::ProjectFileState>,
    /// The keys no longer read that each project's applied file gives, with the
    /// commit it was read at. Kept in memory only.
    pub ignored_keys: BTreeMap<ProjectId, (String, Vec<String>)>,
    /// What the build's services offer for the settings that name one, put in by
    /// the host. It is not built from events.
    pub catalog: BTreeMap<String, crate::settings::Choice>,
    /// Each runtime's check of what an agent's input box shows, by runtime id,
    /// for the runtimes that have one, put in by the host. It is not built from
    /// events.
    pub input_checks: BTreeMap<String, crate::launch::InputCheck>,
    /// The open milestones each project's or area's tracker last listed, with
    /// each one's due date as `YYYY-MM-DD` when the tracker gives one.
    pub milestones: BTreeMap<ProjectId, crate::schedule::Catalog>,
    /// Each project's and area's web addresses, put in by the host after each batch
    /// from what the parts give. It is not built from events.
    pub addresses: BTreeMap<ProjectId, Addresses>,
    pub terminals: BTreeMap<AgentId, String>,
    /// The address git clones each project's repository from, put in by the
    /// host after each batch from [`crate::Part::clone_addresses`]. A work folder
    /// whose checkout is missing is cloned from it. It is not built from events.
    pub clone_addresses: BTreeMap<ProjectId, String>,
    /// The daemon's folder, beside its event log, holding one folder per project
    /// that the project's readers run in ([`World::readers_folder`]). Set by the
    /// daemon at start, not by events; none runs readers in no folder.
    pub readers: Option<std::path::PathBuf>,
    /// The daemon's folder of worktrees: a project's `authors = N` worktrees are
    /// `<this>/<project>/<n>` on each machine with a checkout of it. Put in by the
    /// daemon at start; none for the default under `$XDG_STATE_HOME/temet-work`.
    pub worktrees: Option<std::path::PathBuf>,
    /// This machine as another machine reaches it over SSH (`daemon_host` in the
    /// configuration), put in by [`crate::Host::set_daemon_host`]. None starts no
    /// agent on another machine.
    pub daemon_host: Option<String>,
    /// This daemon's own machine by name ([`World::here`]), put in by the host and kept
    /// in no store. None calls it `local`.
    pub here: Option<MachineId>,
    /// What each machine's file lists, by machine ([`crate::listing`]).
    pub listings: BTreeMap<MachineId, crate::listing::Listing>,
    /// The `[[agent]]`s the machine file lists, put in by
    /// [`crate::Host::set_listed_agents`]. It is not built from events.
    pub listed_agents: Vec<crate::machine::ListedAgent>,
    /// When each issue last changed, from the times events were applied at.
    pub updated: Updated,
    /// Whether a person has held the daemon (`temet-work hold`, or
    /// `temet-workd --hold`) and not resumed it. While held, no new work starts and
    /// every issue is paused ([`World::paused`]); an issue with a pull request merged still merges the rest.
    pub held: bool,
    /// When the hold began, in milliseconds since 1970: the time its event was
    /// applied at ([`World::apply_at`]). None while the daemon is not held, and
    /// in a world replayed without times.
    pub held_since: Option<u64>,
    /// How a person ran each milestone ([`crate::milestone_run`]), by project or area and name. A
    /// milestone not listed is worked with its group. A hold wins over any of them.
    pub milestone_runs: BTreeMap<(ProjectId, MilestoneId), crate::milestone_run::MilestoneRun>,
    /// Editable saved lists, with their exact body and version.
    pub order_bodies: BTreeMap<(ProjectId, String), (u64, serde_json::Value)>,
    /// The issue numbers each `order` record of `issues/…` keeps, by project and key, with the
    /// record's version: the order a person gave the issues of a milestone ([`World::kept_place`]).
    pub order_lists: BTreeMap<(ProjectId, String), (u64, Vec<String>)>,
    /// The agents a person stopped (`temet-work stop AGENT`), each with when, in milliseconds since
    /// 1970 ([`World::apply_at`]; none in a world replayed without times). Nothing waits on or is
    /// told to such an agent, its stop is asked for until it ends, and it stays stopped after a restart of its issue.
    pub person_stops: BTreeMap<AgentId, Option<u64>>,
    /// The issues a person stopped an agent of and has not started again
    /// (`temet-work start ISSUE`), each with the first agent stopped on it since
    /// it last started. No agent starts on such an issue ([`World::stopped_by`]).
    pub stopped_issues: BTreeMap<IssueId, AgentId>,
    /// The state of each project's channel that is followed
    /// ([`Event::ChannelChanged`]): connected or lost. A project whose channel is
    /// off is not listed.
    pub channels: BTreeMap<ProjectId, crate::model::Channel>,
    /// The writes outside clients asked for, by their ids
    /// ([`crate::write`]), finished ones among them, so an id sent again
    /// makes nothing.
    pub writes: BTreeMap<String, crate::write::WriteRecord>,
    pub pending_creations: BTreeSet<String>,
    /// Each project that left the configuration and has gone
    /// (`World::drop_left`), as it was when it went, until the file lists it
    /// again.
    pub gone: BTreeMap<ProjectId, Project>,
    /// How many events have been applied.
    pub applied: u64,
    /// When each agent's state word changed, from the times events were
    /// applied at ([`World::apply_at`]); a world replayed without times has
    /// none.
    pub activity: Activity,
    /// Each live agent's latest reading of its session, put in by the host after
    /// each batch from what the parts give; it is not logged. The last one of an
    /// agent that ends becomes an [`Event::AgentUsed`].
    pub readings: BTreeMap<AgentId, Reading>,
    /// The program that reads each live agent's session on its machine, for an
    /// agent whose runtime has a reader, put in by the host after each batch
    /// from what the parts give. It is not built from events.
    pub usage_programs: BTreeMap<AgentId, Program>,
    /// The gigabytes that must stay free on the disk that holds each machine's
    /// work folders (`disk_free_min`), put in by [`crate::Host::set_disk_limits`].
    /// A machine not listed has no limit.
    pub disk_limits: BTreeMap<MachineId, u64>,
    /// The latest reading of the free space on the disk that holds each machine's
    /// work folders, put in by the host after each batch and not logged. Below its
    /// limit a machine starts no new agent (`World::waits_for_disk`).
    pub disk_free: BTreeMap<MachineId, crate::model::DiskReading>,
    /// Spaces occupied by held worktrees, kept only in memory.
    pub tree_sizes: BTreeMap<FolderId, crate::work_health::TreeSample>,
    /// Account turn failures and recovery attempts, rebuilt from events and stored.
    pub health: BTreeMap<crate::model::Account, crate::outage::Health>,
    /// Recent launch attempts and unresolved external starts, by work item and role.
    pub launches: BTreeMap<crate::admission::Key, Vec<crate::admission::Attempt>>,
    /// Account quota waits and their single recovery probe.
    pub quotas: BTreeMap<crate::quota::Key, crate::quota::Quota>,
    /// The accounts the machine file declares, by name ([`Event::AccountSet`],
    /// [`Event::AccountRemoved`]). The `account` setting names those an agent may
    /// start under ([`crate::accounts`]).
    pub account_folders: BTreeMap<String, crate::model::AccountFolder>,
    /// The corpus variants the machine file declares, by name
    /// ([`Event::VariantSet`], [`Event::VariantRemoved`]). The `variant` setting
    /// names the one a role's agents run ([`crate::variants`]).
    pub variants: BTreeMap<String, crate::variants::Variant>,
    /// The daemon's folder of variant config folders: an agent that runs a variant
    /// with config or work pieces gets `<this>/<its id>`, built on its machine.
    /// Put in by the daemon at start; with none, such a variant cannot start.
    pub variant_folders: Option<std::path::PathBuf>,
    /// The program that checks each declared account's sign-in on its machine,
    /// for an account whose runtime has a check, put in by the host after each
    /// batch from [`crate::Part::sign_in_programs`].
    pub sign_in_programs: BTreeMap<crate::model::Account, Program>,
    /// The daemon's clock at the latest batch, with its time zone's offset,
    /// for what `status` shows ([`crate::model::Clock`]). It is not built from
    /// events.
    pub clock: crate::model::Clock,
    pub slots: BTreeMap<MachineId, crate::machine::Limits>,
    pub requests: BTreeMap<crate::capacity::Slot, u64>,
    pub grants: BTreeMap<crate::capacity::Slot, u64>,
    pub active_slots: BTreeSet<crate::capacity::Slot>,
    pub legacy_slot_holders: BTreeMap<IssueId, MachineId>,
    /// The done issues whose plan and review rounds the store keeps but this
    /// world was not loaded with ([`crate::objects::HeldOut`]). A reopen drops an
    /// issue from it. Empty for a world replayed from events.
    pub held_out: BTreeMap<IssueId, crate::objects::HeldOut>,
    /// How many agents of each role it has started, and the highest decision
    /// number made, so new ones are numbered on when a store loads only
    /// running agents and open issues' decisions.
    pub counters: Counters,
    /// The notes on issues ([`crate::model::Note`]), by id. A world loaded from
    /// a store holds those of open issues; a done issue's are read from the
    /// store when a command asks.
    pub notes: BTreeMap<String, crate::model::Note>,
    /// Each issue's workflow, as a person or an outside client set it last
    /// ([`Event::WorkflowSet`]), by issue.
    pub workflows: BTreeMap<IssueId, crate::model::IssueWorkflow>,
    /// Graph identities of checked workflow definitions, rebuilt on load.
    pub workflow_graphs: BTreeMap<IssueId, [u8; 32]>,
    /// Each issue's steps ([`crate::model::IssueStep`]), by issue and number.
    pub steps: BTreeMap<(IssueId, u32), crate::model::IssueStep>,
    /// Each client record ([`crate::records::Record`]) by project, kind and
    /// key, without its body, which the store keeps.
    pub records: BTreeMap<(ProjectId, String, String), crate::records::Record>,
    /// The highest record version each project has given, removed or not, so
    /// none is given twice.
    pub record_tops: BTreeMap<ProjectId, u64>,
    /// Each client text ([`crate::records::Text`]) by project and key, without
    /// its text, which the store keeps.
    pub texts: BTreeMap<(ProjectId, String), crate::records::Text>,
    /// The lease of each open step on an issue this daemon decides for, as
    /// its machine last renewed it ([`crate::steps::Leases`]): kept in
    /// memory only, so a renewal writes nothing.
    pub leases: crate::steps::Leases,
    /// Each project's client leases ([`crate::model::ClientLease`]), by
    /// project, kind and key, held or not: a lease given or lapsed keeps its
    /// epoch here.
    pub client_leases: BTreeMap<crate::leases::LeaseKey, crate::model::ClientLease>,
    /// When each held client lease on a project this daemon keeps the leases of
    /// lapses, as its holder last took or renewed it ([`crate::leases::Terms`]).
    /// Kept in memory only.
    pub lease_terms: crate::leases::Terms,
    /// The claims this daemon holds in a store it shares with other daemons
    /// ([`crate::claims::Claims`]), put in by the daemon and not kept. `None` for a
    /// lone daemon, which writes and decides everything.
    pub claims: Option<crate::claims::Claims>,
    /// When temet-work linked each issue as blocked by another, by (issue, the
    /// issue it waits for), from [`Event::DependencyLinked`]. Built from the events
    /// this daemon applied and not kept.
    pub links_made: BTreeMap<(IssueId, IssueId), u64>,
    /// The projects whose eval cases a person asked for
    /// ([`crate::cases::CaseProject`]).
    pub case_projects: BTreeMap<ProjectId, crate::cases::CaseProject>,
    /// What each replaced author pushed and posted, by that author, as
    /// [`Event::HandoverRead`] reported it ([`crate::handover`]); not kept.
    pub handovers: BTreeMap<AgentId, crate::handover::Handover>,
    /// The eval cases, by project and key, without their diffs and texts,
    /// which the store alone keeps ([`crate::cases::Case`]).
    pub cases: BTreeMap<(ProjectId, String), crate::cases::Case>,
    /// Each group's last analysis ([`crate::offering`]).
    pub analyses: BTreeMap<GroupId, crate::offering::Analysis>,
    /// The changes the analyst offered.
    pub offerings: BTreeMap<crate::ids::OfferingId, crate::offering::Offering>,
    /// The score groups below their interval, by key, until a trend read
    /// finds them back inside.
    pub falls: BTreeMap<String, crate::offering::Fall>,
    /// The latest trend read.
    pub trends: Option<crate::trend::TrendsRead>,
    /// Runtimes that accept a named agent directly.
    pub native_agents: std::collections::BTreeSet<String>,
    /// Each runtime's instruction paths, from the parts at start; not stored.
    pub instruction_rules: BTreeMap<String, crate::offering::InstructionRules>,
    /// The runtimes that report a running cost, from the parts at start; not
    /// stored.
    pub cost_runtimes: std::collections::BTreeSet<String>,
    /// The runtimes that can fork a session, from the parts at start; not stored.
    pub fork_runtimes: std::collections::BTreeSet<String>,
    /// Whether a part sends lessons to the session store; not stored.
    pub takes_lessons: bool,
    /// Whether a part runs replays; not stored.
    pub takes_replays: bool,
    /// Whether a part checks an offering's stages; not stored.
    pub takes_stage_checks: bool,
    /// The check of each offering's stages, by offering.
    pub offering_checks: BTreeMap<crate::ids::OfferingId, crate::offering::CheckRun>,
}

/// When each issue last changed: the time of the last event after which its
/// record differed. Only events applied with a time ([`World::apply_at`]) set
/// one; a world replayed without times has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Updated {
    /// The time, in milliseconds since 1970, by issue.
    at: BTreeMap<IssueId, u64>,
    revisions: BTreeMap<IssueId, u64>,
    /// A mark of each issue's record after the last event, to tell whether the
    /// next one changed it ([`mark`]).
    marks: BTreeMap<IssueId, u64>,
}

impl Updated {
    /// When `issue` last changed, in milliseconds since 1970; none when no event
    /// with a time changed it.
    pub fn at(&self, issue: &IssueId) -> Option<u64> {
        self.at.get(issue).copied()
    }

    /// Sets when `issue` last changed, or forgets it: for the copy a
    /// [`crate::objects::Snapshot`] keeps, which compares times alone.
    pub(crate) fn set_at(&mut self, issue: &IssueId, at: Option<u64>) {
        match at {
            Some(at) => self.at.insert(issue.clone(), at),
            None => self.at.remove(issue),
        };
    }

    /// The revision an issue's current record carries.
    pub fn revision(&self, issue: &IssueId) -> u64 {
        self.revisions.get(issue).copied().unwrap_or(0)
    }

    pub(crate) fn set_revision(&mut self, issue: &IssueId, revision: u64) {
        if revision == 0 {
            self.revisions.remove(issue);
        } else {
            self.revisions.insert(issue.clone(), revision);
        }
    }

    /// The times a store kept, with each issue marked as it is now, as after
    /// the last event applied to it.
    pub(crate) fn restore(
        at: BTreeMap<IssueId, u64>,
        revisions: BTreeMap<IssueId, u64>,
        issues: &BTreeMap<IssueId, Issue>,
    ) -> Self {
        let marks = issues.iter().map(|(id, i)| (id.clone(), mark(i))).collect();
        Self {
            at,
            marks,
            revisions,
        }
    }

    pub(crate) fn remember(&mut self, issue: &Issue) {
        self.marks.insert(issue.id.clone(), mark(issue));
    }

    fn advance(&mut self, issue: &IssueId) {
        *self.revisions.entry(issue.clone()).or_default() += 1;
    }

    /// Marks every issue as it is now, and stamps `at_ms` on each whose mark
    /// changed, when there is a time.
    fn note(&mut self, issues: &BTreeMap<IssueId, Issue>, at_ms: Option<u64>) -> BTreeSet<IssueId> {
        let mut dirty = BTreeSet::new();
        for (id, issue) in issues {
            let m = mark(issue);
            let changed = match self.marks.get_mut(id) {
                Some(old) if *old == m => false,
                Some(old) => {
                    *old = m;
                    true
                }
                None => {
                    self.marks.insert(id.clone(), m);
                    true
                }
            };
            if changed {
                self.advance(id);
                dirty.insert(id.clone());
            }
            if let (true, Some(at)) = (changed, at_ms) {
                self.at.insert(id.clone(), at);
            }
        }
        dirty
    }
}

/// A mark of an issue's record: two records with different marks differ. Text
/// that changes only together with the issue's stage or a count is marked by
/// that count; the checks' and points' states are marked whole.
fn mark(i: &Issue) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    (
        &i.id,
        &i.title,
        &i.milestone,
        &i.depends_on,
        &i.publication,
        &i.pieces,
        i.order,
    )
        .hash(&mut h);
    (i.stage, &i.group, &i.folder, &i.other_folders).hash(&mut h);
    i.flow
        .as_ref()
        .map(|flow| (&flow.stage, flow.generation))
        .hash(&mut h);
    i.plan
        .as_ref()
        .map(|p| (p.checks.len(), p.repos.len(), p.settings.len()))
        .hash(&mut h);
    (i.finding(), &i.selection.closing).hash(&mut h);
    (i.review_ok, i.checks_ok, &i.pulls, &i.merged, i.fix.len()).hash(&mut h);
    (
        &i.branches,
        &i.fork_pulls,
        &i.branches_checked,
        &i.open_pull_branches,
        &i.linked_branches,
        &i.closed,
        i.main_red.len(),
    )
        .hash(&mut h);
    (
        i.told,
        i.fix_keeps_round,
        i.round,
        i.closed_by_loop,
        &i.after_merge,
    )
        .hash(&mut h);
    let replies: usize = i.reviews.iter().map(|r| r.replies.len()).sum();
    (
        i.selection.requests,
        i.selection.fixes,
        i.selection.start.is_some(),
    )
        .hash(&mut h);
    (
        &i.heads,
        &i.selection.readiness,
        &i.selection.failed_check,
        i.selection.start.as_ref().map(|s| &s.seats),
    )
        .hash(&mut h);
    i.preparation.sequence.hash(&mut h);
    i.pending_command()
        .map(|c| (&c.stage, c.step, &c.head, c.problem.is_some()))
        .hash(&mut h);
    (i.has_merged, i.review_waived, i.reviews.len(), replies).hash(&mut h);
    for c in i.plan.iter().flat_map(|p| &p.checks) {
        c.state.hash(&mut h);
    }
    for r in &i.reviews {
        r.states.hash(&mut h);
    }
    i.moved.hash(&mut h);
    if let Some(write) = &i.selection.issued {
        write.serial.hash(&mut h);
    }
    i.person_checks.hash(&mut h);
    (i.send_backs, &i.escalations).hash(&mut h);
    h.finish()
}

impl World {
    /// Builds the state from events in order, with every effect they asked for.
    pub fn replay<'a>(events: impl IntoIterator<Item = &'a Event>) -> (Self, Vec<Effect>) {
        Self::default().replay_onto(events)
    }

    /// Builds the state from events in order onto this world, with every effect
    /// they asked for. A plain model in the log is bound to the catalog's default
    /// runtime where the log set no global one.
    pub fn replay_onto<'a>(
        mut self,
        events: impl IntoIterator<Item = &'a Event>,
    ) -> (Self, Vec<Effect>) {
        let mut effects = Vec::new();
        for event in events {
            self.reserve_logged_step(event);
            effects.extend(self.apply(event));
        }
        (self, effects)
    }

    /// Builds the state from events in order onto this world, each applied at
    /// the time it was logged with ([`World::apply_at`]), with every effect they
    /// asked for.
    pub fn replay_at<'a>(
        mut self,
        events: impl IntoIterator<Item = (u64, &'a Event)>,
    ) -> (Self, Vec<Effect>) {
        let mut effects = Vec::new();
        for (at_ms, event) in events {
            effects.extend(self.replay_event_at(at_ms, event));
        }
        (self, effects)
    }

    /// Replays one logged event, keeping the number of a recorded client step.
    pub fn replay_event_at(&mut self, at_ms: u64, event: &Event) -> Vec<Effect> {
        self.reserve_logged_step(event);
        self.apply_at(at_ms, event)
    }

    /// Applies one event and returns what the daemon must do. It gives no issue
    /// a time it changed: [`World::apply_at`] does.
    pub fn apply(&mut self, event: &Event) -> Vec<Effect> {
        let event = &*crate::redact::event(event);
        self.record_launch(None, event);
        self.record_quota(None, event);
        self.record_outage(None, event);
        let before = self.on_limit_before(event);
        let out = self.change(0, event);
        self.note_limit(before, None);
        let dirty = self.updated.note(&self.issues, None);
        self.update_summaries(event, 0, dirty);
        self.note_activity(event, None);
        out
    }

    /// Applies one event that happened at `at_ms`, a Unix time in milliseconds,
    /// and returns what the daemon must do. Each issue whose record it changed, a
    /// hold ([`World::held_since`]) and a person's stop ([`World::person_stops`]) date from `at_ms`.
    pub fn apply_at(&mut self, at_ms: u64, event: &Event) -> Vec<Effect> {
        self.apply_redacted_at(at_ms, &crate::redact::event(event))
    }

    pub(crate) fn apply_redacted_at(&mut self, at_ms: u64, event: &Event) -> Vec<Effect> {
        let new_note = match event {
            Event::NoteWritten { note } if !self.notes.contains_key(&note.id) => {
                Some(note.id.clone())
            }
            _ => None,
        };
        self.record_launch(Some(at_ms), event);
        self.record_quota(Some(at_ms), event);
        self.record_outage(Some(at_ms), event);
        let before = self.on_limit_before(event);
        let mut out = self.change(at_ms, event);
        self.note_limit(before, Some(at_ms));
        let dirty = self.updated.note(&self.issues, Some(at_ms));
        self.update_summaries(event, at_ms, dirty);
        self.note_activity(event, Some(at_ms));
        if matches!(
            event,
            Event::AfterMergeRan { .. }
                | Event::StageRunFinished { .. }
                | Event::ReviewWorkFinished { .. }
                | Event::MergeCheckRan { passed: false, .. }
        ) {
            for note in self.notes.values_mut().filter(|n| n.at == self.applied) {
                note.at_ms = at_ms;
            }
        }
        if *event == Event::Held && self.held_since.is_none() {
            self.held_since = Some(at_ms);
        }
        if let Event::MilestoneRunSet {
            project, milestone, ..
        }
        | Event::MilestoneActionDue {
            project, milestone, ..
        } = event
            && let Some(run) = self
                .milestone_runs
                .get_mut(&(project.clone(), milestone.clone()))
        {
            run.since_ms.get_or_insert(at_ms);
        }
        match event {
            Event::WriteAsked { id, .. } => {
                if let Some(w) = self.writes.get_mut(id)
                    && w.asked_ms == 0
                {
                    w.asked_ms = at_ms;
                }
            }
            Event::WriteDone { id, .. } | Event::WriteFailed { id, .. } => {
                if let Some(w) = self.writes.get_mut(id) {
                    w.finished_ms.get_or_insert(at_ms);
                }
            }
            Event::NoteWritten { note } => {
                if let Some(n) = self.notes.get_mut(&note.id)
                    && n.at_ms == 0
                {
                    n.at_ms = at_ms;
                }
            }
            Event::AgentStarted {
                agent,
                issue: Some(id),
                ..
            } => {
                if let Some(s) = self.issues.get_mut(id).and_then(|i| i.started_by.as_mut())
                    && s.at_ms == 0
                    && self.agents.get(agent).is_some_and(|a| a.started == s.at)
                {
                    s.at_ms = at_ms;
                }
            }
            Event::ExperimentStarted { experiment } => {
                if let Some(e) = self.experiments.get_mut(&experiment.id)
                    && e.started_ms == 0
                {
                    e.started_ms = at_ms;
                }
            }
            Event::ExperimentEnded { experiment, .. } => {
                if let Some(e) = self.experiments.get_mut(experiment)
                    && e.ended_ms.is_none()
                {
                    e.ended_ms = Some(at_ms);
                }
            }
            _ => (),
        }
        let reviewing = match event {
            Event::AgentStarted {
                issue: Some(issue),
                role: Role::Reviewer,
                ..
            }
            | Event::Told { issue, .. }
            | Event::StageTold { issue, .. } => Some(issue),
            Event::Briefed { agent, issue }
                if self
                    .agents
                    .get(agent)
                    .is_some_and(|a| a.role == Role::Reviewer) =>
            {
                Some(issue)
            }
            _ => None,
        };
        if let Some(i) = reviewing.and_then(|id| self.issues.get_mut(id))
            && matches!(i.stage, Stage::InReview { .. })
            && i.told
            && let Some(report) = i.tests.as_mut().filter(|t| t.round == i.round)
        {
            report.started_ms.get_or_insert(at_ms);
        }
        if let Some(n) = new_note.and_then(|id| self.notes.get(&id))
            && n.session.is_some()
        {
            out.push(Effect::Noted {
                note: Box::new(n.clone()),
            });
        }
        if let Event::AgentStoppedByPerson { agent } = event
            && let Some(at) = self.person_stops.get_mut(agent)
        {
            at.get_or_insert(at_ms);
        }
        out
    }

    /// Notes in [`World::activity`] that `event` was applied, at `at_ms` when
    /// it had a time, with the word of the agent whose state it may have
    /// changed.
    fn note_activity(&mut self, event: &Event, at_ms: Option<u64>) {
        let named = match event {
            Event::AgentStarted { agent, .. }
            | Event::AgentChanged { agent, .. }
            | Event::AgentNotStarted { agent, .. }
            | Event::Continued { agent, .. } => self.agents.get(agent),
            _ => None,
        };
        let word = named.map(|a| (&a.id, StateWord::from(&a.state)));
        self.activity.note(word, at_ms);
    }

    /// The folder `agent` runs in: an author's work folder, or the readers'
    /// folder a refiner, reviewer, arbiter or investigator runs in, as it was
    /// worked out when the agent started. None when it runs in no folder.
    pub fn agent_folder(&self, agent: &Agent) -> Option<std::path::PathBuf> {
        if agent.discussion.is_some() {
            return self.readers_folder(
                &self.folders_of(self.issues.get(agent.issue.as_ref()?)?),
                &agent.machine,
            );
        }
        if let Some(f) = agent.folder.as_ref().and_then(|f| self.folders.get(f)) {
            return Some(std::path::PathBuf::from(f.work_path()));
        }
        match (
            agent.role,
            agent.issue.as_ref().and_then(|i| self.issues.get(i)),
        ) {
            (Role::Author, _) => None,
            (Role::Investigator, _) => self
                .groups
                .get(&agent.group)
                .and_then(|g| self.investigator_place(g).1),
            (role, Some(issue)) => self.reader_place(issue, role).1,
            (_, None) => None,
        }
    }

    /// Changes the state for one event and returns what the daemon must do.
    fn change(&mut self, at: u64, event: &Event) -> Vec<Effect> {
        let _graphs = crate::milestone_run::GraphPass::begin();
        let mut workflows = crate::workflow::Pass::default();
        let stage = self.stage_before(event);
        self.applied += 1;
        let due_before = self.switch_backs_due();
        let done_before = self.done_in_case_projects();
        let mut out = Vec::new();
        match event {
            Event::IssueBodyObserved {
                issue,
                hash,
                excerpt,
            } => {
                self.summaries.bodies.insert(
                    issue.clone(),
                    crate::summary::Body {
                        hash: hash.clone(),
                        excerpt: excerpt.clone(),
                        observed_ms: at,
                    },
                );
            }
            Event::SummaryStarted { reservation } => self.summaries.reserve(reservation),
            Event::SummarySettled {
                reservation,
                outcome,
                said,
                unsent,
            } => self
                .summaries
                .settle(at, reservation, outcome, said, *unsent),
            Event::FolderAdded {
                folder,
                project,
                machine,
                path,
                kind,
            } => {
                let f = self
                    .folders
                    .entry(folder.clone())
                    .or_insert_with(|| Folder {
                        id: folder.clone(),
                        project: project.clone(),
                        machine: machine.clone(),
                        path: path.clone(),
                        holder: None,
                        leaving: false,
                        kind: kind.clone(),
                        prepared: None,
                        prepared_commit: None,
                        work: None,
                        removing: None,
                        switch_back: None,
                        clones: false,
                        keeper: None,
                    });
                if f.path != *path || f.machine != *machine || f.kind != *kind {
                    f.prepared = None;
                    f.prepared_commit = None;
                    f.switch_back = None;
                }
                f.project = project.clone();
                f.machine = machine.clone();
                f.path = path.clone();
                f.kind = kind.clone();
                f.leaving = false;
            }
            Event::FolderClones { folder, clones } => {
                if let Some(f) = self.folders.get_mut(folder) {
                    f.clones = *clones;
                }
            }
            Event::FolderKept { folder, keeper } => {
                if let Some(f) = self.folders.get_mut(folder) {
                    f.keeper = Some(keeper.clone()).filter(|k| k != &f.machine);
                }
            }
            Event::LocalNamed { machine } => {
                if self.counters.local.is_none() {
                    self.counters.local = Some(machine.clone());
                    self.name_local(machine);
                }
            }
            Event::MachineListed { machine, listing } => {
                let mut listing = listing.clone();
                listing.since_ms = match self.listings.get(machine) {
                    Some(old) => old.since_ms,
                    None => at,
                };
                self.listings.insert(machine.clone(), *listing);
            }
            Event::IssueHomed { issue, machine } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    i.home = Some(machine.clone());
                }
            }
            Event::WorktreeRemoved { folder } | Event::WorktreeLeft { folder } => {
                let left = matches!(event, Event::WorktreeLeft { .. });
                if let Some(f) = self.folders.get_mut(folder)
                    && f.removing.take().is_some()
                {
                    f.prepared = None;
                    f.prepared_commit = None;
                    let issue_worktree = f.work.take().is_some();
                    if f.leaving && (left || !issue_worktree) {
                        self.folders.remove(folder);
                    }
                }
            }
            Event::SwitchBackFinished { machine, path } => {
                for f in self.folders.values_mut().filter(|f| {
                    f.machine == *machine
                        && f.path.trim_end_matches('/') == path.trim_end_matches('/')
                }) {
                    f.switch_back = None;
                }
            }
            Event::TidyProof { issue, proof } => self.record_tidy(issue, proof),
            Event::TidyStarted { reservation } => self.reserve_tidy(reservation),
            Event::Tidied { report } => self.retire_tidy(report),
            Event::TidyFinished { request } => self.finish_tidy(*request),
            Event::FolderPrepared {
                folder,
                issue,
                commit,
            } => {
                let work = self.worktree_for(folder, issue).map(|(path, _)| path);
                if let Some(f) = self.folders.get_mut(folder)
                    && f.holder.as_ref() == Some(issue)
                {
                    f.prepared = Some(issue.clone());
                    f.prepared_commit = commit.clone();
                    f.work = work;
                }
                if let Some(i) = self.issues.get(issue)
                    && matches!(i.stage, Stage::Working | Stage::Fixing { .. })
                    && self.running(issue, Role::Author).is_none()
                    && let Some(group) = i.group.clone()
                {
                    out.extend(
                        self.author_start(&group, issue)
                            .into_iter()
                            .filter(|e| matches!(e, Effect::StartAgent { .. })),
                    );
                }
            }
            Event::FolderRemoved { folder } => {
                if let Some(f) = self.folders.get_mut(folder) {
                    f.leaving = true;
                }
            }
            Event::RepositoryObserved { project, update } => {
                self.repository_feeds
                    .entry(project.clone())
                    .or_default()
                    .apply(update);
            }
            Event::RepositoryChanged { change } => {
                self.repository_feeds
                    .entry(change.project.clone())
                    .or_default()
                    .record(change);
            }
            Event::ProjectRemoved { project } => {
                if let Some(p) = self.projects.get_mut(project) {
                    p.leaving = true;
                }
            }
            Event::GroupRemoved { group } => {
                if let Some(g) = self.groups.get_mut(group) {
                    g.leaving = true;
                }
            }
            Event::LogStarted { id } => {
                self.log.get_or_insert_with(|| id.clone());
            }
            Event::LoopRulesChanged => self.counters.one_round = true,
            Event::IssueFlowsEnabled => self.enable_issue_flows(&mut out),
            Event::AfterMergeStagesEnabled => self.counters.after_merge_stages = true,
            Event::StageModelsKept => self.counters.stage_models_kept = true,
            Event::ProjectAdded {
                project,
                tracker,
                name,
                code_host,
                repo,
            } => {
                let p = self
                    .projects
                    .entry(project.clone())
                    .or_insert_with(|| Project {
                        id: project.clone(),
                        tracker: String::new(),
                        name: String::new(),
                        code_host: String::new(),
                        repo: String::new(),
                        leaving: false,
                        listed: Default::default(),
                        merge_check: None,
                        after_merge: Default::default(),
                    });
                p.tracker = tracker.clone();
                p.name = name.clone();
                p.listed = (tracker.clone(), name.clone());
                p.code_host = code_host.clone().unwrap_or_else(|| tracker.clone());
                p.repo = repo.clone().unwrap_or_else(|| name.clone());
                p.leaving = false;
                self.gone.remove(project);
                self.follow_project_tracker(project);
            }
            Event::ProjectFileRead {
                project,
                commit,
                text,
                briefs,
            } => self.read_project_file(project, commit, text.as_deref(), briefs),
            Event::FlowFileUnread {
                project,
                commit,
                why,
            } => {
                if let Some(state) = self.project_files.get_mut(project)
                    && state.commit == *commit
                {
                    state.flow_unread = Some(why.clone());
                }
            }
            Event::NoticeChanged { owner, change } => self.change_notice(owner, change),
            Event::Landed {
                project,
                upto,
                history,
                baseline,
                ..
            } => {
                if self.projects.contains_key(project) {
                    let state = self.project_files.entry(project.clone()).or_default();
                    state.landed = Some(upto.clone());
                    if let Some(head) = baseline {
                        state.history_from = Some(head.clone());
                    }
                    for record in history {
                        self.remember(record.clone(), true);
                    }
                }
            }
            Event::AreaDefined {
                area,
                name,
                projects,
                tracker,
                tracker_name,
            } => {
                self.areas.insert(
                    area.clone(),
                    Area {
                        id: area.clone(),
                        name: name.clone(),
                        projects: projects.clone(),
                        tracker: tracker.clone(),
                        tracker_name: tracker_name.clone(),
                    },
                );
            }
            Event::ProjectCommandsSet { project, ci, .. } => {
                if self.projects.contains_key(project) {
                    let scope = Scope::Project(project.clone());
                    match ci.filter(|c| !c).map(Value::Flag) {
                        Some(v) => self.put(&scope, None, "ci", &v, FILE),
                        None => {
                            self.remove_setting(&(scope, None, "ci".to_string()));
                        }
                    }
                }
            }
            Event::SettingSet {
                scope,
                role,
                key,
                value,
                by,
            } => {
                let bound = self.bound_key(key);
                if key == "review_rounds" {
                    self.old_rounds_set(scope, *role, by, Some(value));
                } else if settings::retired(key) {
                } else if let Some(role) = settings::kept_role(scope, *role, &bound, by) {
                    if key == "model" {
                        self.drop_plain_model(scope, role, by);
                        self.plain_models
                            .insert((scope.clone(), role), bound.clone());
                    }
                    self.overturn_agents_value(scope, role, &bound, by);
                    self.put(scope, role, &bound, value, by);
                }
            }
            Event::SettingUnset {
                scope,
                role,
                key,
                by,
            } => {
                let bound = self.bound_key(key);
                if key == "review_rounds" {
                    self.old_rounds_set(scope, *role, by, None);
                } else if settings::retired(key) {
                } else if let Some(role) = settings::kept_role(scope, *role, &bound, by) {
                    let plain = (key == "model")
                        .then(|| self.drop_plain_model(scope, role, by))
                        .flatten();
                    self.overturn_agents_value(scope, role, &bound, by);
                    self.remove_setting(&(scope.clone(), role, plain.unwrap_or(bound)));
                }
            }
            Event::GroupCreated {
                group,
                name,
                projects,
                areas,
                milestones,
                refining_at_once,
                model,
                queue_low,
                investigate_every,
                does,
                agents,
            } => {
                if let Some(m) = model {
                    let key = self.bound_key("model");
                    let scopes = projects
                        .iter()
                        .map(|p| Scope::Project(p.clone()))
                        .chain(areas.iter().map(|a| Scope::Area(a.clone())));
                    for scope in scopes {
                        if !self
                            .settings
                            .contains_key(&(scope.clone(), None, key.clone()))
                        {
                            self.put(&scope, None, &key, &Value::Text(m.clone()), FILE);
                            self.plain_models.insert((scope, None), key.clone());
                        }
                    }
                }
                self.groups.insert(
                    group.clone(),
                    Group {
                        id: group.clone(),
                        name: name.clone(),
                        projects: projects.clone(),
                        areas: areas.clone(),
                        milestones: milestones.clone(),
                        refining_at_once: (*refining_at_once).max(1),
                        queue_low: *queue_low,
                        investigate_every: investigate_every.unwrap_or(INVESTIGATE_EVERY),
                        leaving: false,
                        does: does.clone().unwrap_or_else(crate::model::every_step),
                        agents: agents.clone(),
                    },
                );
            }
            Event::IssueSynced {
                labels,
                issue,
                title,
                milestone,
                depends_on,
                order,
                from_outside,
                closed,
            } => {
                let entry = self.issues.entry(issue.clone()).or_insert_with(|| Issue {
                    id: issue.clone(),
                    labels: None,
                    paths: Vec::new(),
                    title: String::new(),
                    milestone: None,
                    depends_on: Vec::new(),
                    publication: Default::default(),
                    pieces: Vec::new(),
                    order: 0,
                    from_outside: *from_outside,
                    stage: Stage::New,
                    home: None,
                    group: None,
                    folder: None,
                    other_folders: Vec::new(),
                    plan: None,
                    review_ok: false,
                    checks_ok: None,
                    main_red: Vec::new(),
                    pulls: BTreeMap::new(),
                    merged: BTreeSet::new(),
                    fork_pulls: Default::default(),
                    branches_checked: Default::default(),
                    open_pull_branches: Default::default(),
                    linked_branches: Default::default(),
                    branches: BTreeMap::new(),
                    heads: BTreeMap::new(),
                    closed: BTreeMap::new(),
                    fix: Vec::new(),
                    told: false,
                    fix_keeps_round: false,
                    review_meters: Vec::new(),
                    round: 0,
                    closed_by_loop: false,
                    after_merge: Default::default(),
                    was_open: false,
                    has_merged: false,
                    review_waived: false,
                    preparation: Default::default(),
                    reviews: Vec::new(),
                    moved: None,
                    person_checks: Vec::new(),
                    send_backs: 0,
                    escalations: Vec::new(),
                    renewed_at: None,
                    started_by: None,
                    measured: None,
                    outcomes: Vec::new(),
                    messages: Vec::new(),
                    peers: Default::default(),
                    tests: None,
                    revised_from: BTreeMap::new(),
                    tells_from: 0,
                    questions: Vec::new(),
                    flow: None,
                    tidy: Default::default(),
                    selection: Default::default(),
                });
                entry.was_open |= !*closed;
                entry.title = title.clone();
                if labels.is_some() {
                    entry.labels.clone_from(labels);
                }
                let moved = entry.milestone != *milestone
                    && !matches!(entry.stage, Stage::New | Stage::Done);
                entry.milestone = milestone.clone();
                entry.depends_on = depends_on.clone();
                for item in &entry.publication.removed {
                    if let crate::plans::Entry::Blocker(on) = item {
                        entry.depends_on.retain(|o| o != on);
                    }
                }
                for item in &entry.publication.present {
                    if let crate::plans::Entry::Blocker(on) = item
                        && !entry.depends_on.contains(on)
                    {
                        entry.depends_on.push(on.clone());
                    }
                }
                if *closed {
                    entry.publication.comparing = false;
                    entry.publication.previous.clear();
                }
                entry.order = *order;
                entry.from_outside = *from_outside;
                if !*closed && entry.stage == Stage::Done && !entry.closed_by_loop {
                    self.held_out.remove(issue);
                    entry.stage = Stage::New;
                    entry.group = None;
                    entry.plan = None;
                    entry.pieces.clear();
                    entry.review_ok = false;
                    entry.forget_checks();
                    entry.paths.clear();
                    entry.pulls.clear();
                    entry.tidy.reopen();
                    entry.merged.clear();
                    entry.branches.clear();
                    entry.fork_pulls.clear();
                    entry.closed.clear();
                    entry.has_merged = false;
                    entry.fix.clear();
                    entry.review_waived = false;
                    entry.reviews.clear();
                    entry.flow = None;
                    entry.selection = crate::selection::Selection {
                        requests: entry.selection.requests,
                        fixes: entry.selection.fixes,
                        ..Default::default()
                    };
                    entry.send_backs = 0;
                    entry.escalations.clear();
                    entry.measured = None;
                }
                if *closed && entry.stage != Stage::Done && !entry.finishing() {
                    entry.close_peers("issue closed");
                    entry.stage = Stage::Done;
                    let folders = entry.take_folders();
                    out.extend(
                        self.agents
                            .values()
                            .filter(|a| {
                                a.discussion.is_none()
                                    && a.issue.as_ref() == Some(issue)
                                    && a.state != AgentState::Ended
                            })
                            .map(|a| Effect::StopAgent {
                                agent: a.id.clone(),
                            }),
                    );
                    self.owe_switch_backs(issue, &folders);
                    self.release(folders, &mut out);
                } else if moved {
                    let item = &self.issues[issue];
                    if item.stage == Stage::Ready
                        && self.out_of_scope(item)
                        && let Some(group) = self.covering_group(item)
                    {
                        self.issues.get_mut(issue).unwrap().group = Some(group);
                    }
                    self.recheck_member(issue, &mut out, &mut workflows);
                }
            }
            Event::MilestoneSynced {
                project,
                milestone,
                due,
                number,
                open,
            } => {
                let listed = self.milestones.entry(project.clone()).or_default();
                if *open {
                    listed.insert(
                        milestone.clone(),
                        crate::model::OpenMilestone {
                            due: due.clone(),
                            number: *number,
                        },
                    );
                } else {
                    listed.remove(milestone);
                }
                if listed.is_empty() {
                    self.milestones.remove(project);
                }
            }
            Event::AgentStarted {
                agent,
                group,
                role,
                issue,
                machine,
                folder,
                secret_digest,
                fresh: _,
                runtime,
                model,
                session_id,
                effort,
                brief,
                base,
                issue_text,
            } => {
                let discussion = self.reserved_discussion(issue.as_ref(), agent);
                if !self.agents.contains_key(agent) {
                    *self.counters.agents.entry(*role).or_default() += 1;
                }
                let called = discussion.is_none()
                    && issue
                        .as_ref()
                        .and_then(|id| self.issues.get(id))
                        .is_some_and(|i| {
                            !self.needs(i, *role) && !self.unheard(&i.id, *role).is_empty()
                        });
                let held = match issue.as_ref().and_then(|id| self.issues.get(id)) {
                    _ if discussion.is_some() || *role != Role::Author => Vec::new(),
                    Some(i) if folder.is_none() || *folder == i.folder => {
                        i.folder.iter().chain(&i.other_folders).cloned().collect()
                    }
                    _ => folder.iter().cloned().collect(),
                };
                let flow = issue
                    .as_ref()
                    .and_then(|id| self.issues.get(id)?.flow.as_ref());
                let seat = if *role == Role::Reviewer {
                    issue
                        .as_ref()
                        .and_then(|id| self.open_seat(id, |_, _, _| true))
                } else {
                    None
                };
                let stage_name = seat
                    .as_ref()
                    .map(|(s, _, _)| s.clone())
                    .or_else(|| issue.as_ref().and_then(|id| self.launch_stage(id, *role)));
                let execution = flow.and_then(|f| f.execution(stage_name.as_deref()?));
                let seat = seat.map(|(_, _, s)| s);
                self.agents.insert(
                    agent.clone(),
                    Agent {
                        id: agent.clone(),
                        refusals: 0,
                        group: group.clone(),
                        role: *role,
                        issue: issue.clone(),
                        machine: machine.clone(),
                        folder: folder.clone(),
                        held,
                        state: AgentState::Idle,
                        started: self.applied,
                        secret_digest: secret_digest.clone(),
                        limits_in_row: 0,
                        limited_ms: None,
                        ended_waited_on: false,
                        lost_waited_on: false,
                        runtime: runtime.clone(),
                        model: model.clone(),
                        moved_from: None,
                        assigned_at: None,
                        briefed: false,
                        unassigned: false,
                        session_id: session_id.clone(),
                        location: None,
                        resumed_from: None,
                        forked_from: None,
                        not_started: false,
                        heard: 0,
                        account: None,
                        effort: effort.clone(),
                        brief: brief.clone(),
                        base: base.clone(),
                        issue_text: issue_text.clone(),
                        corpus: None,
                        variant: None,
                        used: None,
                        called,
                        by_person: discussion.is_some(),
                        discussion: discussion.as_ref().map(|(n, _)| *n),
                        worked_since_heard: false,
                        stopped_idle: false,
                        heads: issue
                            .as_ref()
                            .and_then(|id| self.issues.get(id))
                            .map(|i| i.heads.clone())
                            .unwrap_or_default(),
                        stage: discussion
                            .as_ref()
                            .map(|(_, s)| s.clone())
                            .or_else(|| stage_name.clone()),
                        execution: execution.filter(|_| discussion.is_none()),
                        seat: seat.clone(),
                    },
                );
                if let Some(id) = issue {
                    self.keep_start_texts(id, brief.iter().chain(issue_text).cloned());
                    if discussion.is_some() {
                        self.issues.get_mut(id).unwrap().selection.start = None;
                        return out;
                    }
                }
                if let Some(id) = issue
                    && self.issues.get(id).is_some_and(|i| i.started_by.is_none())
                {
                    let joins: Vec<RuleId> = self
                        .rules
                        .values()
                        .filter(|r| self.joins(r, id, group))
                        .map(|r| r.id)
                        .collect();
                    let at = self.applied;
                    if let Some(i) = self.issues.get_mut(id) {
                        i.started_by = Some(crate::model::Start {
                            group: group.clone(),
                            at,
                            at_ms: 0,
                        });
                    }
                    for r in joins {
                        if let Some(t) = self.rules.get_mut(&r).and_then(|r| r.trial.as_mut()) {
                            t.issues.push(id.clone());
                        }
                    }
                }
                let open = issue.as_ref().is_some_and(|id| self.review_open(id));
                if let Some(i) = issue.as_ref().and_then(|id| self.issues.get_mut(id))
                    && (i.to_tell() == Some(*role)
                        || (*role == Role::Reviewer && i.active_review().is_some()))
                {
                    if *role == Role::Reviewer {
                        i.revised_from.clear();
                        if let Some(rev) = i
                            .flow
                            .as_mut()
                            .and_then(|f| f.review_mut(stage_name.as_deref()?))
                            && let Some(seat_name) = seat.as_ref()
                        {
                            rev.seat_state.entry(seat_name.clone()).or_default().told =
                                rev.pre_worktree || open;
                            i.sync_review();
                        } else {
                            i.told = open;
                        }
                    } else {
                        i.told = true;
                    }
                }
            }
            Event::AgentStage {
                location,
                agent,
                stage,
                execution,
                seat,
            } => {
                let target = if let Some(a) = self.agents.get_mut(agent) {
                    a.location.clone_from(location);
                    let prev_seat = a.stage.clone().zip(a.seat.clone());
                    a.stage = Some(stage.clone());
                    a.execution = Some(*execution);
                    a.seat.clone_from(seat);
                    Some((a.role, a.issue.clone(), prev_seat))
                } else {
                    None
                };
                let open = matches!(&target, Some((_, Some(id), _)) if self.review_open(id));
                if let Some((Role::Reviewer, Some(issue), prev_seat)) = target
                    && let Some(i) = self.issues.get_mut(&issue)
                    && let Some(flow) = i.flow.as_mut()
                {
                    if let Some((old, prev)) = prev_seat
                        && (old != *stage || seat.as_ref() != Some(&prev))
                        && let Some(r) = flow.review_mut(&old)
                        && let Some(st) = r.seat_state.get_mut(&prev)
                        && st.verdict.is_none()
                    {
                        st.told = false;
                    }
                    if let Some(rev) = flow
                        .review_mut(stage)
                        .filter(|r| r.generation == *execution)
                        && let Some(name) = seat
                    {
                        rev.seat_state.entry(name.clone()).or_default().told =
                            rev.pre_worktree || open;
                    }
                    if flow.review.is_some() {
                        i.sync_review();
                    }
                }
            }
            Event::StageEntered {
                issue,
                stage,
                source_note,
            } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    let flow = i.flow.get_or_insert_with(Default::default);
                    flow.stage.clone_from(stage);
                    flow.generation = flow.generation.max(1);
                    let round = *flow.stage_rounds.entry(stage.clone()).or_insert(1);
                    if let Some(note_id) = source_note {
                        flow.stage_results.insert(
                            stage.clone(),
                            crate::model::StageResult {
                                note_id: note_id.clone(),
                                generation: flow.generation,
                                round,
                            },
                        );
                    }
                }
            }
            Event::SeatReviewRecorded {
                issue,
                stage,
                generation,
                round,
                seat,
                agent,
                verdict,
                failed,
                open,
                dispute,
                report,
            } => {
                self.apply_seat_review(
                    issue,
                    stage,
                    *generation,
                    *round,
                    seat,
                    agent.as_ref(),
                    verdict,
                    failed,
                    open,
                    *dispute,
                    report.as_ref(),
                    &mut out,
                    &mut workflows,
                );
            }
            Event::StageTold {
                issue,
                stage,
                generation,
                seat,
                upto,
            } => {
                let applied = if *upto == 0 { self.applied } else { *upto };
                let mut matched = false;
                if let Some(i) = self.issues.get_mut(issue)
                    && (*upto == 0 || *upto >= i.tells_from)
                    && let Some(flow) = i.flow.as_mut()
                    && flow.execution(stage) == Some(*generation)
                    && i.selection.start.as_ref().is_none_or(|r| {
                        r.recipient.is_none()
                            || (seat.is_none()
                                && flow.stage == *stage
                                && r.execution == *generation)
                    })
                {
                    matched = true;
                    if let (Some(rev), Some(seat_name)) = (flow.review_mut(stage), seat.as_ref()) {
                        rev.seat_state.entry(seat_name.clone()).or_default().told = true;
                        i.revised_from.clear();
                        i.sync_review();
                    } else {
                        i.told = true;
                    }
                }
                if matched {
                    for a in self.agents.values_mut().filter(|a| {
                        a.works_on(issue)
                            && a.stage.as_deref() == Some(stage.as_str())
                            && a.execution == Some(*generation)
                            && (seat.is_none() || a.seat == *seat)
                    }) {
                        a.heard = applied;
                    }
                }
            }
            Event::ReviewMetered { issue, meter } => {
                self.record_review_meter(issue, meter, &mut out)
            }
            Event::Told { issue, upto } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.flow.is_none()
                    && (*upto == 0 || *upto >= i.tells_from)
                {
                    i.told = true;
                    let role = i.to_tell();
                    if role == Some(Role::Reviewer) {
                        i.revised_from.clear();
                    }
                    let applied = if *upto == 0 { self.applied } else { *upto };
                    if let Some(a) = role.and_then(|r| {
                        self.agents
                            .values_mut()
                            .find(|a| a.role == r && a.works_on(issue))
                    }) {
                        a.heard = applied;
                    }
                }
            }
            Event::WorkflowSet { workflow } | Event::WorkflowRenamed { workflow, .. } => {
                if self
                    .workflows
                    .get(&workflow.issue)
                    .is_none_or(|kept| kept.at_ms <= workflow.at_ms && kept != workflow)
                {
                    let id = &workflow.issue;
                    let previous = self.controlled(id).then(|| self.issue_flow(id));
                    if self.workflows.get(id).and_then(|w| w.stages.as_ref())
                        != workflow.stages.as_ref()
                        && let Some(i) = self.issues.get_mut(id)
                        && i.selection
                            .start
                            .as_ref()
                            .is_some_and(|r| r.command.is_some())
                    {
                        i.selection.start = None;
                    }
                    if let Event::WorkflowRenamed { renames, .. } = event
                        && let Some(i) = self.issues.get_mut(&workflow.issue)
                    {
                        i.selection.rename(renames);
                        for project in &i.after_merge {
                            if let Some(p) = self.projects.get_mut(project) {
                                p.after_merge.rename(&workflow.issue, renames);
                            }
                        }
                    }
                    self.index_workflow_graph(workflow);
                    self.workflows
                        .insert(workflow.issue.clone(), workflow.clone());
                    self.resume_workflow(id, &mut out, &mut workflows);
                    if let Some(old) = previous {
                        self.released_actions(id, &old, &mut workflows, &mut out);
                    }
                }
            }
            Event::CorpusRead {
                subject,
                side,
                half,
            } => self.keep_corpus(subject, *side, half),
            Event::StepStarted { step }
            | Event::StepChanged { step }
            | Event::StepEnded { step }
            | Event::StepLost { step } => self.keep_step(step),
            Event::StepsFolded { issue, steps } => {
                let mut steps = steps.clone();
                if let Some(machine) = &self.counters.local {
                    let named = crate::naming::Naming(machine);
                    steps.iter_mut().for_each(|s| named.id(&mut s.machine));
                }
                self.keep_imported(issue, &steps)
            }
            Event::StepsImported { issue, steps } => self.keep_imported(issue, steps),
            Event::StepFeedback {
                issue,
                step,
                feedback,
            } => self.keep_feedback(issue, *step, feedback),
            Event::StepOutcomeSent { issue, step, sent } => {
                self.keep_outcome_sent(issue, *step, sent);
            }
            Event::RecordSet { record } => self.keep_record(record),
            Event::RecordRemoved {
                project,
                kind,
                key,
                version,
                ..
            } => self.drop_record(project, kind, key, *version),
            Event::TextKept {
                project,
                key,
                version,
                at_ms,
            } => self.keep_text_mark(project, key, *version, *at_ms),
            Event::LeaseTaken { lease }
            | Event::LeaseGiven { lease }
            | Event::LeaseLapsed { lease } => {
                self.keep_lease(lease);
            }
            Event::CasesAsked { .. }
            | Event::CasesListed { .. }
            | Event::CaseFound { .. }
            | Event::CaseRefused { .. }
            | Event::CaseText { .. }
            | Event::CaseRan { .. } => self.apply_case(event),
            Event::NoteWritten { note } => {
                if !self.notes.contains_key(&note.id) {
                    let mut kept = note.clone();
                    kept.at = self.applied;
                    self.notes.insert(kept.id.clone(), kept);
                }
            }
            Event::MessageSent { message } => {
                if let Some(i) = self.issues.get_mut(&message.issue)
                    && i.keep_message(message, self.applied)
                {
                    out.extend(self.deliveries(&message.issue));
                }
            }
            Event::QuestionAsked { issue, question } => {
                let stage = self
                    .agents
                    .get(&question.from)
                    .and_then(|a| a.stage.as_deref());
                let arbiter = self
                    .running_for(issue, Role::Arbiter, stage, None)
                    .is_some();
                if let Some(i) = self.issues.get_mut(issue)
                    && !i.questions.iter().any(|q| q.n == question.n)
                {
                    if !question.stall
                        && question.from_role == Role::Reviewer
                        && let Some(review) = i.flow.as_mut().and_then(|f| f.review_mut(stage?))
                    {
                        review.disputed = true;
                    }
                    i.questions.push(question.clone());
                    if !arbiter
                        && i.stage != Stage::Done
                        && let Some(group) = i.group.clone()
                    {
                        out.push(Effect::StartAgent {
                            group,
                            role: Role::Arbiter,
                            issue: issue.clone(),
                            folder: None,
                        });
                    }
                }
            }
            Event::MessageHeard {
                issue,
                message,
                agent,
                resumed,
            } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && let Some(pos) = i.messages.iter().position(|m| {
                        m.n == *message && m.heard_by.is_none() && m.not_heard.is_none()
                    })
                {
                    i.messages[pos].heard_by = Some(agent.clone());
                    i.peers.pending.remove(&pos);
                    if let Some(a) = self.agents.get_mut(agent) {
                        if *resumed && a.worked_since_heard && a.state == AgentState::Idle {
                            i.finish_questions(
                                a.role,
                                Some(agent),
                                "recipient finished the turn without answering",
                            );
                        } else if !resumed && !matches!(a.state, AgentState::Working { .. }) {
                            a.worked_since_heard = false;
                        }
                    }
                }
            }
            Event::MessageNotHeard {
                issue,
                message,
                why,
            } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && let Some(pos) = i.messages.iter().position(|m| m.n == *message)
                {
                    i.failed_delivery(pos, why);
                }
            }
            Event::AgentChanged { agent, state, lost } => {
                if *state == AgentState::Ended {
                    self.end_agent_step(agent, *lost, at);
                }
                let waited_on = self.agents.get(agent).is_some_and(|a| {
                    self.waiting_on(a)
                        && !self
                            .account_of(a)
                            .is_some_and(|account| self.account_failing(&account))
                });
                if let Some(a) = self.agents.get_mut(agent)
                    && a.state != AgentState::Ended
                {
                    if a.discussion.is_none()
                        && let Some(i) = a.issue.as_ref().and_then(|id| self.issues.get_mut(id))
                    {
                        if *state == AgentState::Ended {
                            i.tidy.ended(a);
                            i.finish_questions(
                                a.role,
                                Some(agent),
                                "recipient ended without answering",
                            );
                        } else if a.worked_since_heard
                            && matches!(
                                state,
                                AgentState::Idle | AgentState::Errored { limit: false, .. }
                            )
                        {
                            i.finish_questions(
                                a.role,
                                Some(agent),
                                "recipient finished the turn without answering",
                            );
                        }
                    }
                    a.state = state.clone();
                    let ended = *state == AgentState::Ended && waited_on;
                    a.ended_waited_on = ended && !lost;
                    a.lost_waited_on = ended && *lost;
                    if matches!(state, AgentState::Working { .. }) {
                        a.worked_since_heard = true;
                    }
                }
                if self.agents.get(agent).is_some_and(|a| self.call_over(a)) {
                    out.push(Effect::StopAgent {
                        agent: agent.clone(),
                    });
                }
            }
            Event::StoppedAfterReminders { agent } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.stopped_idle = true;
                }
            }
            Event::AgentNotStarted { agent, why } => {
                let mut warm = None;
                if let Some(a) = self.agents.get_mut(agent)
                    && a.state != AgentState::Ended
                {
                    a.state = AgentState::Ended;
                    a.ended_waited_on = false;
                    a.lost_waited_on = false;
                    a.not_started = true;
                    warm.clone_from(&a.forked_from);
                }
                if let Some(warm) = warm {
                    self.fork_failed(agent, &warm, why, at);
                }
                if let Some(a) = self.agents.get(agent)
                    && let Some(i) = a.issue.as_ref().and_then(|id| self.issues.get_mut(id))
                {
                    let reason =
                        format!("the session {agent} resumed to hear it ended at once: {why}");
                    for pos in 0..i.messages.len() {
                        if i.messages[pos].heard_by.as_ref() == Some(agent) {
                            i.messages[pos].heard_by = None;
                            i.failed_delivery(pos, &reason);
                        }
                    }
                    if a.called {
                        i.lose_recipient(a.role, &reason);
                    }
                }
                let investigating = self
                    .investigations
                    .values()
                    .find(|i| i.running() && !i.done && &i.agent == agent)
                    .map(|i| i.group.clone());
                if let Some(group) = investigating {
                    let fresh = AgentId::new(self.next_investigator(&[]));
                    if let Some(i) = self.investigations.get_mut(&group) {
                        i.agent = fresh;
                    }
                }
            }
            Event::SessionResumed {
                agent,
                from,
                session_id,
            } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.resumed_from = Some(from.clone());
                    a.session_id = Some(session_id.clone());
                }
            }
            Event::SessionForked { agent, warm } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.forked_from = Some(warm.clone());
                }
            }
            Event::SessionNotForked { agent, warm, why } => {
                self.fork_failed(agent, warm, why, at);
            }
            Event::WarmAsked { .. } | Event::WarmChanged { .. } => self.apply_warm(event),
            Event::AgentResumeAsked { agent, at } => out.push(Effect::ResumeAgent {
                at: at.clone(),
                agent: agent.clone(),
            }),
            Event::AgentByPerson { agent } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.by_person = true;
                }
            }
            Event::SessionNotResumed { .. } => {}
            Event::AgentRefusal { agent } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.refusals = a.refusals.saturating_add(1);
                }
            }
            Event::AgentUsed {
                agent,
                tokens,
                requests,
                cost_cents,
            } => {
                let added = |w: &Self| {
                    w.agents
                        .get(agent)
                        .and_then(|a| a.used)
                        .and_then(|u| u.added_cents)
                        .map_or(0, i128::from)
                };
                let before = added(self);
                crate::used::record(self, agent, *tokens, *cost_cents, *requests);
                let issue = self
                    .agents
                    .get(agent)
                    .filter(|a| a.discussion.is_none())
                    .and_then(|a| a.issue.clone());
                if let Some(issue) = issue {
                    let change = added(self) - before;
                    self.spend_on(&issue, change);
                }
            }
            Event::SessionFound { agent, session_id } => {
                if let Some(a) = self.agents.get_mut(agent)
                    && a.session_id.is_none()
                {
                    a.session_id = Some(session_id.clone());
                }
            }
            Event::Continued { agent, .. } => {
                if let Some(a) = self.agents.get_mut(agent)
                    && a.state != AgentState::Ended
                {
                    a.state = AgentState::Working {
                        doing: String::new(),
                    };
                }
            }
            Event::PromptRecorded { issue, receipt, .. } => {
                self.keep_start_texts(
                    issue,
                    receipt
                        .parts
                        .iter()
                        .chain(receipt.alternative.iter().flatten())
                        .map(|part| part.key.clone()),
                );
            }
            Event::PromptDelivered { .. }
            | Event::LaunchPending { .. }
            | Event::LaunchSettled { .. }
            | Event::QuotaTurnRan { .. } => {}
            Event::QuotaProbe {
                account,
                retry_ms,
                probe,
                limit_only,
            } => {
                if let Some(q) = self.quotas.get_mut(account)
                    && q.retry_ms == *retry_ms
                    && !q.sent
                {
                    q.probe.clone_from(probe);
                    q.limit_only = *limit_only;
                    q.agent = match probe {
                        Some(crate::outage::Probe::Agent { agent }) => Some(agent.clone()),
                        _ => None,
                    };
                }
            }
            Event::AccountProbe {
                account,
                retry_ms,
                probe,
            } => {
                if let Some(h) = self.health.get_mut(account)
                    && h.retry_ms == Some(*retry_ms)
                    && h.agent.is_none()
                {
                    h.probe.clone_from(probe);
                }
            }
            Event::AgentAccount { agent, account } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.account = Some(account.clone());
                }
            }
            Event::AccountSet {
                account,
                runtime,
                machine,
                folder,
            } => {
                self.account_folders.insert(
                    account.clone(),
                    crate::model::AccountFolder {
                        runtime: runtime.clone(),
                        machine: machine.clone(),
                        folder: folder.clone(),
                    },
                );
            }
            Event::LimitReset { .. } | Event::UsageRead { .. } => {}
            Event::AccountRemoved { account } => {
                self.account_folders.remove(account);
            }
            Event::AgentVariant { agent, variant } => {
                if let Some(a) = self.agents.get_mut(agent) {
                    a.variant = Some(variant.clone());
                }
            }
            Event::VariantSet { id, variant } => {
                self.variants.insert(id.clone(), variant.clone());
            }
            Event::PersonalSchedulesSet { definitions } => {
                self.set_personal_schedules(definitions, at)
            }
            Event::ScheduleChanged {
                project,
                name,
                change,
            } => {
                if let crate::schedule::Change::Milestones {
                    action,
                    until,
                    until_stage,
                    milestones,
                } = &**change
                {
                    let mut members = Vec::new();
                    for milestone in milestones {
                        let limit = (*until, until_stage);
                        members.extend(self.move_milestone(
                            project,
                            milestone,
                            *action,
                            limit,
                            (at > 0).then_some(at),
                        ));
                    }
                    for id in members {
                        self.recheck_member(&id, &mut out, &mut workflows);
                    }
                } else {
                    self.apply_schedule(project, name, at, change, &mut out);
                }
            }
            Event::VariantRemoved { id } => {
                self.variants.remove(id);
            }
            Event::PlanWritten { issue, plan } => {
                let done = self.stop(issue, &[Role::Refiner]);
                if let Some(i) = self.issues.get_mut(issue)
                    && i.stage == Stage::Refining
                {
                    if i.plan.as_ref().is_some_and(|old| old.change != plan.change)
                        && let Some(flow) = &mut i.flow
                    {
                        flow.waived_reviews.clear();
                    }
                    i.selection.closing = None;
                    i.plan = Some(plan.clone());
                    i.publication.functions.clone_from(&plan.functions);
                    i.publication.repositories.clone_from(&plan.repos);
                    i.stage = Stage::Ready;
                    out.extend(done);
                    i.publication.revision = i.publication.revision.saturating_add(1);
                    if i.publication.retry_ms.is_none() {
                        i.publication.problem = None;
                    }
                    self.plans.dirty.remove(issue);
                    i.publication.comparing = !plan.functions.is_empty();
                    if i.publication.comparing {
                        i.publication.previous = self.plans.keys_of(issue);
                        out.push(Effect::ComparePlan {
                            issue: issue.clone(),
                            revision: i.publication.revision,
                        });
                    } else {
                        let flow = workflows.definition(self, issue);
                        self.finish_comparison(issue, &mut out, flow);
                        self.plan_changed(issue, &mut out);
                    }
                }
            }
            Event::PlanCompared { issue, revision } => {
                if self.issues.get(issue).is_some_and(|i| {
                    i.publication.comparing
                        && i.publication.revision == *revision
                        && i.stage == Stage::Ready
                }) {
                    let flow = workflows.definition(self, issue);
                    self.finish_comparison(issue, &mut out, flow);
                    self.plan_changed(issue, &mut out);
                }
            }
            Event::PlanPublished { issue, result } => {
                for entry in &result.removed {
                    if let crate::plans::Entry::Blocker(on) = entry {
                        self.links_made.remove(&(issue.clone(), on.clone()));
                    }
                }
                if let Some(i) = self.issues.get_mut(issue) {
                    i.published(result, at);
                    self.queue_plan(issue, &mut out);
                }
            }
            Event::PlanObserved {
                issue,
                started,
                seen,
                absent,
            } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    i.observed(seen, absent, *started);
                    self.queue_plan(issue, &mut out);
                }
            }
            Event::Refined {
                issue,
                title,
                checks,
                send,
            } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    if let Some(title) = title {
                        i.title.clone_from(title);
                    }
                    if let Some(checks) = checks {
                        i.person_checks.clone_from(checks);
                    }
                }
                if *send {
                    self.send_to_refiner(issue, &mut out);
                    if let Some(i) = self.issues.get_mut(issue)
                        && i.stage == Stage::Refining
                    {
                        i.publication.comparing = false;
                    }
                }
            }
            Event::PullRequestReady {
                issue,
                pull,
                pulls,
                replies,
                tests,
            } => {
                let flow_def = workflows.definition(self, issue);
                let reviewed = !flow_def.has(Step::Author) || flow_def.has(Step::Review);
                let first = self
                    .issues
                    .get(issue)
                    .and_then(|i| self.repos_of(i).into_iter().next());
                if let Some(i) = self.issues.get_mut(issue)
                    && !i.preparation.pending()
                {
                    i.selection.readiness.clear();
                    i.selection.failed_check = None;
                    i.paths = tests.as_ref().map(|t| t.paths.clone()).unwrap_or_default();
                    if i.block_to_answer().is_some()
                        && let Some(r) = i
                            .block_to_answer_index()
                            .and_then(|index| i.reviews.get_mut(index))
                    {
                        r.replies.extend(replies.iter().cloned());
                    }
                    let old = pull.clone().zip(first.clone()).map(|(n, repo)| (repo, n));
                    for (repo, number) in old
                        .into_iter()
                        .chain(pulls.iter().map(|(r, n)| (r.clone(), n.clone())))
                    {
                        let previous = i.pulls.insert(repo.clone(), number.clone());
                        if previous.as_ref() != Some(&number) {
                            if previous.is_some()
                                && let Some(flow) = &mut i.flow
                            {
                                flow.waived_reviews.clear();
                            }
                            if previous.is_some() {
                                i.tidy.replace(&repo);
                            }
                            i.merged.remove(&repo);
                            i.branches.remove(&repo);
                            i.fork_pulls.remove(&repo);
                            i.heads.remove(&repo);
                            i.review_waived = false;
                        }
                        i.closed.remove(&repo);
                    }
                    if matches!(i.stage, Stage::Working | Stage::Fixing { .. }) {
                        if let Some(submitted) = tests.as_ref() {
                            for path in &submitted.paths {
                                if i.pulls.get(&path.repo) == Some(&path.pull)
                                    && !path.head.is_empty()
                                {
                                    i.heads.insert(path.repo.clone(), path.head.clone());
                                }
                            }
                            for job in &submitted.preparation {
                                if !job.head.is_empty() {
                                    i.heads.insert(job.repo.clone(), job.head.clone());
                                }
                            }
                            if let Some(repo) = &first
                                && !submitted.head.is_empty()
                            {
                                i.heads.insert(repo.clone(), submitted.head.clone());
                            }
                        }
                        if !i.preparation.begin(tests, first.as_ref()) {
                            Self::enter_ready(i, issue, flow_def, reviewed, tests, &mut out);
                        }
                        self.next_stage_job(issue, &mut out, &mut workflows);
                    }
                }
            }
            Event::ReviewWorkFinished {
                issue,
                repo,
                sequence,
                result,
            } => self.finish_stage_job(issue, repo, *sequence, result, &mut out, &mut workflows),
            Event::StageRunFinished {
                issue,
                step,
                result,
            } => self.finish_command(issue, *step, result, at, &mut out, &mut workflows),
            Event::BugTestRan { issue, round, run } => {
                let due = self.issues.get(issue).and_then(|i| self.bug_test_due(i));
                if due == Some(*round)
                    && let Some(i) = self.issues.get_mut(issue)
                    && let Some(tests) = i.tests.as_mut()
                {
                    tests.bug = Some(run.clone());
                    if i.review_request().is_some() {
                        self.offer_requested(issue, &mut out);
                    }
                }
            }
            Event::HandoverRead {
                from,
                repos,
                unread,
                ..
            } => self.keep_handover(from, repos, unread),
            Event::AuthorRenewed { issue, .. } => {
                let at = self.applied;
                if let Some(i) = self.issues.get_mut(issue) {
                    i.renewed_at = Some(at);
                }
            }
            Event::ReviewFinished {
                issue,
                round,
                verdict,
                failed,
                open,
                size,
                opened,
                took_ms,
            } => {
                if self
                    .issues
                    .get(issue)
                    .is_some_and(|i| i.flow.is_none() && !i.preparation.pending())
                {
                    let person = self.person_merges(issue);
                    let one_round = self.one_round();
                    let old_rounds = self.old_review_rounds(issue);
                    let arbiter_running = self.running(issue, Role::Arbiter).is_some();
                    let reviewer = self.running(issue, Role::Reviewer).map(|a| a.id.clone());
                    let ran_as = reviewer.as_ref().and_then(|r| self.ran_as(r));
                    let arbiters = self.stop(issue, &[Role::Arbiter]);
                    let failed_again = self.failed_again(issue, *round, "review block", false);
                    let renewed = self
                        .running(issue, Role::Author)
                        .filter(|a| self.renewed_past(a))
                        .map(|a| a.id.clone());
                    if let Some(i) = self.issues.get_mut(issue)
                        && i.stage == (Stage::InReview { round: *round })
                    {
                        Self::judge(i, None, *round, failed.as_deref(), open.as_deref());
                        let names_done_when = failed.as_ref().is_some_and(|f| !f.is_empty());
                        let blocks = matches!(verdict, Verdict::Block { .. })
                            && (!one_round || names_done_when);
                        if blocks {
                            i.settle_approvals(Outcome::SentBack);
                        } else {
                            i.settle_blocks(Outcome::BorneOut);
                        }
                        let points = match verdict {
                            Verdict::Approve => Vec::new(),
                            Verdict::Block { points } => points.clone(),
                        };
                        let tests = i.tests.clone().filter(|t| t.round == *round);
                        let heads = i.pull_heads();
                        i.reviews.push(Review {
                            size: size.clone(),
                            opened: opened.clone(),
                            took_ms: *took_ms,
                            round: *round,
                            reviewer,
                            approve: !blocks,
                            states: match open {
                                Some(_) => vec![PointState::Open; points.len()],
                                None => Vec::new(),
                            },
                            points,
                            replies: Vec::new(),
                            outcome: None,
                            ran_as,
                            tests,
                            heads,
                        });
                        i.review_ok = !blocks;
                        match verdict {
                            _ if !blocks => Self::try_merge(i, person, &mut out),
                            Verdict::Block { points }
                                if !one_round && u64::from(*round) < old_rounds =>
                            {
                                Self::send_back(
                                    i,
                                    *round,
                                    points.clone(),
                                    false,
                                    arbiters,
                                    &mut out,
                                );
                                Self::step_up(i, failed_again, &mut out);
                                if let Some(agent) = renewed {
                                    Self::stop_instead_of_fix(&i.id, agent, &mut out);
                                }
                            }
                            _ => {
                                if let Some(group) = i.group.clone() {
                                    i.stage = Stage::Arbitration { round: *round };
                                    if !arbiter_running {
                                        out.push(Effect::StartAgent {
                                            group,
                                            role: Role::Arbiter,
                                            issue: issue.clone(),
                                            folder: None,
                                        });
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Event::MainRecovered { issue, repo } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    i.main_red.retain(|m| &m.repo != repo);
                }
            }
            Event::ChecksFinished { issue, .. }
                if self.issues.get(issue).is_some_and(|i| {
                    i.move_serial().is_some() && i.pulls.is_empty()
                        || i.in_pre_worktree_review()
                        || i.pending_command().is_some_and(|job| job.pre)
                        || i.preparing().is_some()
                        || i.preparation.awaiting_push()
                }) => {}
            Event::ChecksFinished {
                issue,
                passed,
                failing,
                on_main,
            } => 'checks: {
                if let Some(i) = self.issues.get_mut(issue)
                    && let Some(crate::selection::Deferred::Advance {
                        phase: phase @ (Stage::InReview { .. } | Stage::Arbitration { .. }),
                        ..
                    }) = i.selection.deferred.as_deref()
                {
                    if *passed {
                        i.checks_ok = Some(true);
                        break 'checks;
                    }
                    i.stage = *phase;
                    i.selection.deferred = None;
                }
                if !on_main.is_empty()
                    && !*passed
                    && self.issues.get(issue).is_some_and(|i| {
                        matches!(i.stage, Stage::InReview { .. } | Stage::Arbitration { .. })
                    })
                {
                    let hold = failing.is_empty();
                    self.main_red(issue, on_main, hold, &mut out);
                    if hold {
                        break 'checks;
                    }
                }
                let person = self.person_merges(issue);
                let def = workflows.flow(self, issue);
                if let Some(i) = self.issues.get_mut(issue) {
                    match i.stage {
                        Stage::InReview { .. } | Stage::Arbitration { .. } => {
                            i.checks_ok = Some(*passed);
                            if !passed
                                && i.pulls.len() == 1
                                && let Some(obs) = i.selection.readiness.values_mut().next()
                            {
                                obs.checks = crate::workflow::PullChecks::Failed;
                            }
                            if *passed {
                                if i.pending_command().is_some() && i.active_review().is_none() {
                                    break 'checks;
                                }
                                Self::try_merge(i, person, &mut out);
                                if let Stage::InReview { round } = i.stage
                                    && !i.review_ok
                                    && !i.in_pre_worktree_review()
                                    && !i.told
                                {
                                    Self::offer_reviews(i, round, def, &mut out);
                                }
                            } else {
                                let points = if failing.is_empty() {
                                    vec!["CI failed".into()]
                                } else {
                                    failing
                                        .iter()
                                        .map(|c| format!("CI check {c} failed"))
                                        .collect()
                                };
                                self.check_failed(issue, points, "CI failed", &mut out);
                            }
                        }
                        _ => {}
                    }
                }
            }
            Event::DecisionMade { decision } => {
                let mut stored = decision.clone();
                if matches!(decision.kind, DecisionKind::Ruling { .. }) {
                    stored.ran_as = self.ran_as(&decision.by);
                }
                self.decisions.insert(decision.id, stored);
                self.counters.last_decision = self.counters.last_decision.max(decision.id.0);
                if let DecisionKind::Experiment {
                    experiment: crate::experiment::ExperimentRef::Split(id),
                } = decision.kind
                    && let Some(e) = self.experiments.get_mut(&id)
                {
                    e.decision = Some(decision.id);
                }
                if let DecisionKind::Question { n } = decision.kind
                    && let Some(i) = self.issues.get_mut(&decision.issue)
                    && let Some(q) = i.questions.iter_mut().find(|q| q.n == n)
                    && q.ruled.is_none()
                {
                    q.ruled = Some(decision.id);
                    if !self.needs(&self.issues[&decision.issue], Role::Arbiter) {
                        out.extend(self.stop(&decision.issue, &[Role::Arbiter]));
                    }
                }
                if let DecisionKind::Ruling { approve } = decision.kind
                    && let Some(i) = self.issues.get(&decision.issue)
                    && i.accepts_reviews()
                    && let Some(rev) = self.ruling_review(&decision.issue, Some(&decision.by))
                {
                    let round = rev.round;
                    let stage = rev.stage.clone();
                    if approve {
                        self.advance_stage(
                            &decision.issue,
                            &stage,
                            &mut out,
                            workflows.definition(self, &decision.issue),
                        );
                    } else {
                        let points = upheld_points(&i.for_review(Some(&stage)), &decision.reason);
                        self.rewind_to_target(
                            &decision.issue,
                            &stage,
                            round,
                            points,
                            true,
                            &mut out,
                            &mut workflows,
                        );
                    }
                } else if let DecisionKind::Ruling { approve } = decision.kind
                    && self
                        .issues
                        .get(&decision.issue)
                        .is_none_or(|i| i.flow.is_none())
                {
                    let done = self.stop(&decision.issue, &[Role::Arbiter]);
                    let person = self.person_merges(&decision.issue);
                    let round = self.issues.get(&decision.issue).map_or(0, |i| i.round);
                    let failed_again = (!approve)
                        .then(|| self.failed_again(&decision.issue, round, "arbiter ruling", true))
                        .flatten();
                    let one_round = self.one_round();
                    let renewed = self
                        .running(&decision.issue, Role::Author)
                        .filter(|a| one_round && self.renewed_past(a))
                        .map(|a| a.id.clone());
                    if let Some(i) = self.issues.get_mut(&decision.issue)
                        && let Stage::Arbitration { round } = i.stage
                    {
                        if approve {
                            out.extend(done);
                            i.review_ok = true;
                            Self::try_merge(i, person, &mut out);
                        } else {
                            let points = if one_round {
                                upheld_points(i, &decision.reason)
                            } else {
                                vec![decision.reason.clone()]
                            };
                            i.settle_approvals(Outcome::SentBack);
                            Self::send_back(i, round, points, one_round, done, &mut out);
                            i.review_waived |= one_round;
                            Self::step_up(i, failed_again, &mut out);
                            if let Some(agent) = renewed {
                                Self::stop_instead_of_fix(&i.id, agent, &mut out);
                            }
                        }
                    }
                }
            }
            Event::DecisionOverturned {
                decision,
                to,
                reason,
                ..
            } => {
                if let Some(d) = self.decisions.get_mut(decision)
                    && *to < d.options.len()
                    && *to != d.chosen
                    && d.overturned_to != Some(*to)
                {
                    d.overturned_to = Some(*to);
                    d.overturn_reason.clone_from(reason);
                    if let DecisionKind::Experiment { experiment } = d.kind {
                        let keep = *to == 0;
                        match experiment {
                            crate::experiment::ExperimentRef::Split(id) => {
                                if let Some(e) = self.experiments.get_mut(&id)
                                    && e.state != crate::experiment::State::Running
                                {
                                    e.state = if keep {
                                        crate::experiment::State::Kept
                                    } else {
                                        crate::experiment::State::Reverted
                                    };
                                }
                            }
                            crate::experiment::ExperimentRef::Rule(id) => {
                                if let Some(r) = self.rules.get_mut(&id)
                                    && matches!(r.state, RuleState::Kept | RuleState::Reverted)
                                {
                                    r.state = if keep {
                                        RuleState::Kept
                                    } else {
                                        RuleState::Reverted
                                    };
                                    if let Some(t) = r.trial.as_mut() {
                                        t.answered = true;
                                    }
                                }
                            }
                        }
                    }
                    if let DecisionKind::Ruling { approve } = d.kind {
                        let issue = d.issue.clone();
                        self.ruling_overturned(*decision);
                        let undone = approve.then(|| self.finding_undone(&issue)).flatten();
                        if let Some(review) = &undone {
                            let round = self.issues[&issue].round.max(1);
                            self.rewind_to_target(
                                &issue,
                                review,
                                round,
                                vec![reason.clone()],
                                false,
                                &mut out,
                                &mut workflows,
                            );
                        }
                        let reviewers = self.stop(&issue, &[Role::Reviewer]);
                        let arbiters = self.stop(&issue, &[Role::Arbiter]);
                        let person = self.person_merges(&issue);
                        let round = self.issues.get(&issue).map_or(0, |i| i.round);
                        let failed_again = approve
                            .then(|| self.failed_again(&issue, round, "overturned", true))
                            .flatten();
                        let reopens = approve && self.waits_after_review(&issue);
                        if let Some(i) = self.issues.get_mut(&issue)
                            && i.finding().is_none()
                        {
                            if reopens {
                                i.reopen_approval();
                            }
                            let sent_back = Self::overturn_ruling(
                                i, approve, person, reason, reviewers, arbiters, &mut out,
                            );
                            if sent_back {
                                i.settle_approvals(Outcome::SentBack);
                                Self::step_up(i, failed_again, &mut out);
                            }
                        }
                    }
                }
            }
            Event::RuleProposed { rule } => {
                if !self.rules.values().any(|r| r.decision == rule.decision) {
                    self.rules.insert(rule.id, rule.clone());
                }
            }
            Event::RuleAnswered { rule, keep } => {
                if let Some(r) = self.rules.get_mut(rule)
                    && r.open_to_person()
                {
                    r.state = if *keep {
                        RuleState::Kept
                    } else {
                        RuleState::Dropped
                    };
                    if let Some(t) = r.trial.as_mut() {
                        t.answered = true;
                    }
                }
            }
            Event::RuleTrialStarted {
                rule,
                group,
                size,
                measure,
                before,
            } => {
                let at = self.applied;
                if let Some(r) = self.rules.get_mut(rule)
                    && r.state == RuleState::Proposed
                {
                    r.state = RuleState::OnTrial;
                    r.trial = Some(crate::model::Trial {
                        group: group.clone(),
                        size: *size,
                        at,
                        measure: *measure,
                        before: before.clone(),
                        issues: Vec::new(),
                        result: None,
                        answered: false,
                    });
                }
            }
            Event::RuleTrialEnded {
                rule,
                before,
                during,
                kept,
                ..
            } => {
                if let Some(r) = self.rules.get_mut(rule)
                    && r.state == RuleState::OnTrial
                    && let Some(t) = r.trial.as_mut()
                {
                    t.result = Some(crate::model::TrialResult {
                        before: *before,
                        during: *during,
                        kept: *kept,
                    });
                    r.state = if *kept {
                        RuleState::Kept
                    } else {
                        RuleState::Reverted
                    };
                }
            }
            Event::ExperimentStarted { experiment } => {
                self.experiments
                    .entry(experiment.id)
                    .or_insert_with(|| (**experiment).clone());
            }
            Event::ExperimentAssigned {
                experiment,
                issue,
                arm,
            } => {
                let added = self.added_on(issue);
                if let Some(e) = self.experiments.get_mut(experiment)
                    && e.state == crate::experiment::State::Running
                    && e.arm_of(issue).is_none()
                {
                    e.members.push(crate::experiment::Member {
                        issue: issue.clone(),
                        arm: *arm,
                    });
                    e.spent_cents = e.spent_cents.saturating_add(added);
                }
            }
            Event::ExperimentEnded { experiment, result } => {
                if let Some(e) = self.experiments.get_mut(experiment)
                    && e.state == crate::experiment::State::Running
                {
                    e.state = if result.kept {
                        crate::experiment::State::Kept
                    } else {
                        crate::experiment::State::Reverted
                    };
                    e.result = Some((**result).clone());
                }
            }
            Event::MergeCheckRan {
                execution,
                attempt,
                issue,
                repo,
                head,
                main,
                passed,
                tail,
            } => {
                if let Some(check) = self
                    .projects
                    .get_mut(repo)
                    .and_then(|p| p.merge_check.as_mut())
                    && check.issue == *issue
                    && check.execution == *execution
                    && check.attempt == *attempt
                    && check.head == *head
                    && check.main.is_none()
                    && self.issues.get(issue).is_some_and(|i| {
                        i.stage == Stage::Merging && i.heads.get(repo) == Some(head)
                    })
                {
                    if *passed {
                        check.main = Some(main.clone());
                        out.push(Effect::Merge {
                            issue: issue.clone(),
                        });
                    } else {
                        let point = format!(
                            "merge check `{}` failed in {repo} on {head} merged onto {main}",
                            self.merge_command(issue, repo)
                                .expect("selected check")
                                .command
                        );
                        self.command_result(
                            issue,
                            repo,
                            head,
                            &format!("merge-check:{main}"),
                            format!("{point}\n{}", crate::tests_changed::tail(tail)),
                        );
                        self.check_failed(issue, vec![point], "merge check failed", &mut out);
                    }
                }
            }
            Event::MergeCheckReleased {
                issue,
                repo,
                execution,
                attempt,
            } => {
                if let Some(p) = self.projects.get_mut(repo)
                    && p.merge_check.as_ref().is_some_and(|c| {
                        c.issue == *issue
                            && c.execution == *execution
                            && c.attempt == *attempt
                            && c.main.is_none()
                    })
                {
                    p.merge_check = None;
                }
            }
            Event::MainMovedBeforeMerge { issue, repo, main } => {
                if let Some(check) = self
                    .projects
                    .get_mut(repo)
                    .and_then(|p| p.merge_check.as_mut())
                    && check.issue == *issue
                    && check.main.as_ref().is_some_and(|m| m != main)
                {
                    check.main = None;
                    if self.counters.issue_flows {
                        check.attempt = check.attempt.saturating_add(1);
                    }
                    out.push(Effect::RunMergeCheck {
                        issue: issue.clone(),
                        repo: repo.clone(),
                    });
                }
            }
            Event::AfterMergeRan {
                key,
                project,
                commit,
                passed,
                tail,
            } => {
                out.extend(self.after_merge_ran(project, commit, key.as_deref(), *passed, tail));
            }
            Event::Merged {
                snapshot,
                issue,
                repo,
                commit,
            } => {
                let project = repo.as_ref().unwrap_or(&issue.project);
                if self.issue_flows_enabled()
                    && (self
                        .issues
                        .get(issue)
                        .is_none_or(|i| i.stage != Stage::Merging || i.merged.contains(project))
                        || self.needs_merge_commit(issue, project)
                            && commit.as_deref().is_none_or(|c| c.trim().is_empty()))
                {
                    return out;
                }
                let person = self.person_merges(issue);
                let overturned = self.overturned_on(issue);
                let at_ms = at;
                let at = self.applied;
                if self
                    .issues
                    .get(issue)
                    .is_some_and(|i| i.stage == Stage::Merging)
                {
                    let project = repo.as_ref().unwrap_or(&issue.project);
                    if !self.issues[issue].merged.contains(project) {
                        if let Some(record) = snapshot
                            && &record.issue == issue
                            && &record.repo == project
                            && self.issues[issue].pulls.get(project) == Some(&record.pull)
                        {
                            let mut record = *record.clone();
                            record.at_ms = at_ms;
                            record.commit.clone_from(commit);
                            self.remember(record, false);
                        }
                        self.queue_after_merge(
                            issue,
                            project,
                            commit.as_deref().unwrap_or(""),
                            &mut out,
                        );
                    }
                }
                let repos = self
                    .issues
                    .get(issue)
                    .map(|i| self.repos_of(i))
                    .unwrap_or_default();
                if let Some(i) = self.issues.get_mut(issue)
                    && i.stage == Stage::Merging
                {
                    i.has_merged = true;
                    match repo {
                        Some(r) => {
                            i.merged.insert(r.clone());
                        }
                        None => i.merged.extend(repos.iter().cloned()),
                    }
                    if repos
                        .iter()
                        .all(|r| i.merged.contains(r) || !i.pulls.contains_key(r))
                    {
                        let close = i.after_merge.is_empty();
                        if close {
                            i.close_peers("issue closed");
                            i.stage = Stage::Done;
                        }
                        i.closed_by_loop = close;
                        i.settle_approvals(Outcome::Merged);
                        i.settle_blocks(Outcome::Overruled);
                        i.measured = Some(crate::model::Measured {
                            overturned,
                            rounds: i.rounds(),
                            at,
                        });
                        let folders = i.take_folders();
                        if close {
                            out.push(Effect::Close {
                                issue: issue.clone(),
                            });
                        }
                        self.owe_switch_backs(issue, &folders);
                        out.extend(
                            self.stop(issue, &[Role::Author, Role::Reviewer, Role::Arbiter]),
                        );
                        self.release(folders, &mut out);
                        self.settle_rulings_kept(issue);
                    } else {
                        if !person {
                            out.push(Effect::Merge {
                                issue: issue.clone(),
                            });
                        }
                    }
                }
            }
            Event::PullConflicts { issue, repo } => {
                let arbiters = self.stop(issue, &[Role::Arbiter]);
                if let Some(i) = self.issues.get_mut(issue)
                    && let Stage::InReview { round } | Stage::Arbitration { round } = i.stage
                {
                    i.review_ok = false;
                    if let Some(obs) = repo
                        .as_ref()
                        .and_then(|repo| i.selection.readiness.get_mut(repo))
                    {
                        obs.conflicting = true;
                    }
                    let which = repo
                        .as_ref()
                        .filter(|_| i.pulls.len() > 1)
                        .map_or_else(String::new, |r| format!(" in {r}"));
                    let branch = repo
                        .as_ref()
                        .or_else(|| i.pulls.keys().next().filter(|_| i.pulls.len() == 1))
                        .and_then(|r| i.branches.get(r))
                        .map_or_else(|| "your own branch".to_string(), Clone::clone);
                    let ruled = repo
                        .as_ref()
                        .or_else(|| i.pulls.keys().next())
                        .cloned()
                        .unwrap_or_else(|| issue.project.clone());
                    let has_rules = match self
                        .settings
                        .get(&(
                            Scope::Project(ruled.clone()),
                            None,
                            crate::flow::FLOW_SETTING.into(),
                        ))
                        .map(|e| &e.value)
                    {
                        Some(crate::settings::Value::Text(t)) => crate::flow::parse(t)
                            .ok()
                            .and_then(|f| f.stage_of(crate::model::Step::Author)?.brief.clone())
                            .is_some_and(|b| !b.trim().is_empty()),
                        _ => false,
                    };
                    let points = vec![if has_rules {
                        format!(
                            "the pull request{which} conflicts with the branch it merges into: bring \
                             {branch} up to date with that branch as {ruled}'s own rules in your brief \
                             say, and push it"
                        )
                    } else {
                        format!(
                            "the pull request{which} conflicts with the branch it merges into: merge \
                             that branch into {branch}, then push {branch}"
                        )
                    }];
                    Self::send_back(i, round, points, true, arbiters, &mut out);
                }
            }
            Event::IssueBranchesRead {
                issue,
                project,
                pulls,
                linked,
            } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    i.branches_checked.insert(project.clone());
                    i.open_pull_branches.insert(project.clone(), pulls.clone());
                    i.linked_branches.insert(project.clone(), linked.clone());
                }
                if let Some(i) = self.issues.get(issue)
                    && matches!(i.stage, Stage::Working | Stage::Fixing { .. })
                    && !self.paused(i)
                    && self.running(issue, Role::Author).is_none()
                    && let Some(group) = &i.group
                {
                    out.extend(
                        self.author_start(group, issue)
                            .into_iter()
                            .filter(|e| matches!(e, Effect::Prepare { .. })),
                    );
                }
            }
            Event::PullBranch {
                issue,
                repo,
                number,
                branch,
                from_fork,
            } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.pulls.get(repo) == Some(number)
                {
                    if *from_fork {
                        i.fork_pulls.insert(repo.clone());
                    } else {
                        i.fork_pulls.remove(repo);
                    }
                    i.branches.insert(repo.clone(), branch.clone());
                }
            }
            Event::PullReadiness {
                issue,
                repo,
                observation,
                withdrawn,
            } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.pulls.get(repo) == Some(&observation.number)
                    && i.heads.get(repo) == Some(&observation.head)
                    && !i.preparation.stale(repo, &observation.head)
                    && !i.merged.contains(repo)
                    && i.stage != Stage::Done
                {
                    if !withdrawn {
                        i.selection
                            .readiness
                            .insert(repo.clone(), observation.clone());
                    } else if i.selection.readiness.get(repo) == Some(observation) {
                        i.selection.readiness.remove(repo);
                    }
                }
            }
            Event::PullHead {
                issue,
                repo,
                number,
                head,
            } => {
                let person = self.person_merges(issue);
                if self.issues.get(issue).is_some_and(|i| {
                    i.pending_command().is_some_and(|j| !j.pre)
                        && i.pulls.get(repo) == Some(number)
                        && !i.preparation.pending()
                        && !i.preparation.stale(repo, head)
                        && i.heads.get(repo).is_some_and(|h| h != head)
                }) {
                    self.cancel_command(issue, at);
                }
                let first = self
                    .issues
                    .get(issue)
                    .and_then(|i| self.repos_of(i).into_iter().next());
                let at = self.applied;
                if let Some(i) = self.issues.get_mut(issue)
                    && !i.in_pre_worktree_review()
                    && i.pulls.get(repo) == Some(number)
                    && (!i.preparation.pending() || i.waiting_for_review())
                    && !i.preparation.stale(repo, head)
                {
                    i.preparation.saw_head(repo);
                    if i.heads.get(repo).is_some_and(|h| h != head) {
                        i.reopen_approval();
                    }
                    if i.waiting_for_review() && i.heads.get(repo).is_some_and(|h| h != head) {
                        i.preparation
                            .replace_head(repo, head, first.as_ref() == Some(repo));
                        if let Some(crate::selection::Deferred::Submit {
                            tests: Some(tests), ..
                        }) = i.selection.deferred.as_deref_mut()
                            && first.as_ref() == Some(repo)
                        {
                            tests.head.clone_from(head);
                        }
                        if matches!(
                            i.selection.deferred.as_deref(),
                            Some(crate::selection::Deferred::Resume(
                                Stage::Arbitration { .. }
                            ))
                        ) {
                            i.selection.deferred = None;
                            i.stage = Stage::Arbitration { round: i.round };
                        }
                    }
                    let before = i.heads.insert(repo.clone(), head.clone());
                    let moved = before.as_ref().filter(|b| *b != head);
                    if moved.is_some()
                        && i.stage == Stage::Merging
                        && (person || !i.merged.contains(repo))
                    {
                        i.selection.release_merge();
                    }
                    let reopen =
                        (i.flow.is_some() && moved.is_some()).then(|| self.issue_flow(issue));
                    let i = self.issues.get_mut(issue).expect("accepted pull head");
                    if let (Stage::InReview { .. } | Stage::Arbitration { .. }, Some(before)) =
                        (i.stage, moved)
                    {
                        if let (Some(flow), Some(def)) = (&mut i.flow, &reopen)
                            && (def.has_commands()
                                || flow.reviews().any(|r| {
                                    !r.pre_worktree && (r.arbitrating || def.has_parallel_stages())
                                })
                                || def.executed_review_stages().iter().any(|s| {
                                    !def.is_pre_worktree(&s.name)
                                        && flow.completed.contains(&s.name)
                                }))
                        {
                            def.restart_reviews(flow);
                            i.review_waived = false;
                            i.sync_review();
                        }
                        Self::revised(i, repo, before, at);
                        if self.counters.issue_flows
                            && reopen
                                .as_ref()
                                .is_some_and(|def| def.has(Step::Author) && !def.has(Step::Review))
                        {
                            i.review_ok = i.pending_command().is_none();
                        }
                    }
                    if let (Stage::Merging, Some(before)) = (i.stage, moved)
                        && !person
                        && !i.merged.contains(repo)
                    {
                        let round = i.round.max(1);
                        i.stage = Stage::InReview { round };
                        i.round = round;
                        if let (Some(flow), Some(def)) = (&mut i.flow, &reopen) {
                            def.restart_reviews(flow);
                            i.review_waived = false;
                            i.sync_review();
                        }
                        Self::revised(i, repo, before, at);
                        if self.counters.issue_flows
                            && reopen
                                .as_ref()
                                .is_some_and(|def| def.has(Step::Author) && !def.has(Step::Review))
                        {
                            i.review_ok = i.pending_command().is_none();
                        }
                    }
                    if person && i.stage == Stage::Merging && moved.is_some() {
                        let round = i.round.max(1).saturating_add(1);
                        if let (Some(flow), Some(def)) = (&mut i.flow, &reopen) {
                            def.restart_reviews(flow);
                            if let Some(first) = &flow.review {
                                flow.stage.clone_from(&first.stage);
                            }
                            for rev in flow.reviews_mut() {
                                rev.round = round;
                            }
                        }
                        i.stage = Stage::InReview { round };
                        i.round = round;
                        i.review_ok = self.counters.issue_flows
                            && reopen
                                .as_ref()
                                .is_some_and(|def| def.has(Step::Author) && !def.has(Step::Review))
                            && i.pending_command().is_none();
                        i.review_waived = false;
                        i.forget_checks();
                        i.told = false;
                        i.revised_from.clear();
                        i.set_checks(CheckState::Running);
                        i.tests = Some(TestReport {
                            round,
                            size: None,
                            started_ms: None,
                            changes: None,
                            base: None,
                            head: first.and_then(|r| i.heads.get(&r).cloned()),
                            bug: None,
                        });
                        if i.plan.as_ref().is_some_and(|p| p.bug_test.is_some()) {
                            out.push(Effect::RunBugTest {
                                issue: issue.clone(),
                                round,
                            });
                        }
                    }
                    if moved.is_some() {
                        self.check_pushed_head(issue, repo, head, &mut out, &mut workflows);
                        if let Some(def) = &reopen {
                            self.defer_restarted_review(issue, def);
                        }
                    }
                }
            }
            Event::PullClosed {
                issue,
                repo,
                number,
            } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.pulls.get(repo) == Some(number)
                {
                    if i.waiting_for_review() {
                        i.selection.deferred = None;
                        i.stage = Stage::InReview {
                            round: i.round.max(1),
                        };
                    }
                    i.reopen_approval();
                    i.preparation.cancel();
                }
                let repos = self
                    .issues
                    .get(issue)
                    .map(|i| self.repos_of(i))
                    .unwrap_or_default();
                let reviewers = self.stop(issue, &[Role::Reviewer]);
                let arbiters = self.stop(issue, &[Role::Arbiter]);
                if let Some(i) = self.issues.get_mut(issue)
                    && !i.in_pre_worktree_review()
                    && i.pulls.get(repo) == Some(number)
                    && let Some(round) = match i.stage {
                        Stage::InReview { round }
                        | Stage::Arbitration { round }
                        | Stage::Fixing { round } => Some(round),
                        Stage::Merging => Some(i.round.max(1)),
                        _ => None,
                    }
                {
                    i.tidy.replace(repo);
                    i.pulls.remove(repo);
                    i.merged.remove(repo);
                    let branch = i
                        .branches
                        .remove(repo)
                        .filter(|_| !i.fork_pulls.remove(repo));
                    i.heads.remove(repo);
                    i.closed.insert(
                        repo.clone(),
                        ClosedPull {
                            number: number.clone(),
                            branch,
                        },
                    );
                    let merged: Vec<String> = repos
                        .iter()
                        .filter(|r| i.merged.contains(*r))
                        .map(ToString::to_string)
                        .collect();
                    let (which, there) = if repos.len() > 1 {
                        (format!(" in {repo}"), " there".to_string())
                    } else {
                        (String::new(), String::new())
                    };
                    let before = match merged.len() {
                        0 => String::new(),
                        1 => format!("{} is merged; ", merged[0]),
                        _ => format!("{} are merged; ", merged.join(", ")),
                    };
                    let point = format!(
                        "{before}pull request {number}{which} was closed without merging: reopen \
                         it if its branch still exists, or open a new one{there}"
                    );
                    i.review_ok = false;
                    i.review_waived = false;
                    out.extend(reviewers);
                    if matches!(i.stage, Stage::Fixing { .. }) {
                        out.extend(arbiters);
                        i.fix.push(point);
                        i.told = false;
                        out.push(Effect::RequestFix {
                            issue: issue.clone(),
                            points: i.fix.clone(),
                        });
                    } else {
                        Self::send_back(i, round, vec![point], true, arbiters, &mut out);
                    }
                }
            }
            Event::MergeRefused { issue, reason } => {
                let repos = self
                    .issues
                    .get(issue)
                    .map(|i| self.repos_of(i))
                    .unwrap_or_default();
                let arbiters = self.stop(issue, &[Role::Arbiter]);
                if let Some(i) = self.issues.get_mut(issue)
                    && i.stage == Stage::Merging
                {
                    let round = i.round.max(1);
                    let merged: Vec<String> = repos
                        .iter()
                        .filter(|r| i.merged.contains(r))
                        .map(ToString::to_string)
                        .collect();
                    let next = repos.iter().find(|r| !i.merged.contains(r));
                    let point = match (next, repos.len()) {
                        (Some(next), n) if n > 1 && merged.is_empty() => {
                            format!("{next} cannot merge: {reason}")
                        }
                        (Some(next), n) if n > 1 => format!(
                            "{} {} merged, {next} cannot merge: {reason}",
                            merged.join(", "),
                            if merged.len() == 1 { "is" } else { "are" },
                        ),
                        _ => format!("the pull request cannot merge: {reason}"),
                    };
                    Self::send_back(i, round, vec![point], true, arbiters, &mut out);
                }
            }
            Event::InvestigationStarted {
                group,
                agent,
                at_ms,
            } => {
                let open = self
                    .investigations
                    .get(group)
                    .is_some_and(Investigation::running);
                if self.groups.contains_key(group) && !open {
                    self.investigations.insert(
                        group.clone(),
                        Investigation {
                            group: group.clone(),
                            agent: agent.clone(),
                            started_ms: *at_ms,
                            ended_ms: None,
                            filed: Vec::new(),
                            done: false,
                        },
                    );
                    out.push(Effect::Investigate {
                        group: group.clone(),
                    });
                }
            }
            Event::DependencyLinked { issue, on, at_ms } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && !i.depends_on.contains(on)
                {
                    i.depends_on.push(on.clone());
                }
                if let Some(i) = self.issues.get_mut(issue) {
                    i.publication
                        .owned
                        .remove(&crate::plans::Entry::Blocker(on.clone()));
                }
                self.links_made.insert((issue.clone(), on.clone()), *at_ms);
            }
            Event::IssueFiled {
                group,
                agent,
                issue,
                title,
                ..
            } => {
                if let Event::IssueFiled {
                    part_of: Some(parent),
                    ..
                } = event
                    && let Some(parent) = self.issues.get_mut(parent)
                    && !parent.pieces.contains(issue)
                {
                    parent.pieces.push(issue.clone());
                }
                self.main_red_filed_as(&issue.project, title, issue);
                if let Some(i) = self.investigations.get_mut(group)
                    && i.running()
                    && &i.agent == agent
                    && !i.filed.contains(issue)
                {
                    i.filed.push(issue.clone());
                }
            }
            Event::Investigated { group, agent } => {
                if let Some(i) = self.investigations.get_mut(group)
                    && i.running()
                    && &i.agent == agent
                {
                    i.done = true;
                    out.extend(self.stop_agent(agent));
                }
            }
            Event::InvestigationEnded { group, at_ms, .. } => {
                if let Some(i) = self.investigations.get_mut(group)
                    && i.running()
                {
                    i.ended_ms = Some(*at_ms);
                    let agent = i.agent.clone();
                    out.extend(self.stop_agent(&agent));
                }
            }
            Event::Assigned { issue, agent, from } => self.assign(issue, agent, from, &mut out),
            Event::Unassigned { issue, agent } => {
                if self.agents.get(agent).is_some_and(|a| a.works_on(issue)) {
                    self.unassign(agent, &mut out);
                }
            }
            Event::Briefed { agent, issue } => self.briefed(agent, issue),
            Event::TrackerReadAsked { project } => {
                *self.tracker_asks.entry(project.clone()).or_default() += 1;
            }
            Event::Held => self.held = true,
            Event::WriteAsked { id, repo, write } => {
                let reservation = if self.writes.contains_key(id) {
                    0
                } else {
                    self.advance_mirror(repo, write)
                };
                let image_branch = matches!(write, crate::write::Write::Image { .. }).then(|| {
                    self.image_branch_for(repo)
                        .unwrap_or_else(|_| crate::settings::DEFAULT_IMAGE_BRANCH.into())
                });
                let project = if write.compound() {
                    self.pending_creations.insert(id.clone());
                    self.issue_target(repo).ok().flatten()
                } else {
                    None
                };
                self.writes.entry(id.clone()).or_insert_with(|| {
                    self.counters.writes += 1;
                    crate::write::WriteRecord {
                        project,
                        creation: None,
                        dispatched_ms: None,
                        retry: None,
                        workflow_error: None,
                        repo: repo.clone(),
                        write: write.clone(),
                        image_branch,
                        progress: crate::write::Progress::Pending,
                        asked_ms: 0,
                        accepted: self.counters.writes,
                        reservation,
                        finished_ms: None,
                    }
                });
            }
            Event::WriteAdvanced { id, step } => {
                if let Some(w) = self.writes.get_mut(id) {
                    w.checkpoint(step)
                }
            }
            Event::InitialWorkflowRefused { id, why, .. } => {
                if let Some(w) = self.writes.get_mut(id) {
                    w.workflow_error = Some(why.clone())
                }
            }
            Event::WriteDone { id, done, .. } => {
                self.pending_creations.remove(id);
                self.finish_mirror(id);
                if let Some(w) = self.writes.get_mut(id) {
                    use crate::write::{Progress, Write, Written, tracks};
                    if matches!(w.progress, Progress::Pending) {
                        for p in self.projects.values().filter(|p| tracks(p, &w.repo)) {
                            match (&w.write, done) {
                                (Write::Issue { .. }, Written::Issue { issue, .. }) => {
                                    let issue = IssueId::new(p.id.0.clone(), issue.to_string());
                                    if w.creation.is_none() && !self.issues.contains_key(&issue) {
                                        out.push(Effect::ReadIssue { issue });
                                    }
                                }
                                (
                                    Write::Milestone { title, due, .. },
                                    Written::Milestone { milestone, .. },
                                ) => {
                                    self.milestones.entry(p.id.clone()).or_default().insert(
                                        MilestoneId::new(title),
                                        crate::model::OpenMilestone {
                                            due: due.clone(),
                                            number: Some(*milestone),
                                        },
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                    w.progress = Progress::Done { done: done.clone() };
                }
            }
            Event::WriteFailed {
                id,
                kind,
                why,
                status,
                ..
            } => {
                self.pending_creations.remove(id);
                self.finish_mirror(id);
                if let Some(w) = self.writes.get_mut(id) {
                    w.progress = crate::write::Progress::Failed {
                        issue: w.creation.as_ref().map(|c| c.issue),
                        url: w.creation.as_ref().map(|c| c.url.clone()),
                        kind: kind.clone(),
                        why: why.clone(),
                        status: *status,
                    };
                }
            }
            Event::StageMoved { issue, change } => {
                self.apply_stage_move(issue, change, at, &mut out)
            }
            Event::MergeIssued { issue, attempt } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.selection.issued.is_none()
                    && i.selection.merge_execution == attempt.execution
                    && i.pulls.get(&attempt.repo) == Some(&attempt.number)
                {
                    i.selection.issued = Some(attempt.clone());
                }
            }
            Event::MergeSettled { issue, attempt } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.selection.issued.as_ref() == Some(attempt)
                {
                    i.selection.issued = None;
                }
            }
            Event::FindingProgress { issue, closing } => {
                self.finding_progress(issue, closing, &mut out);
            }
            Event::FindingClosed {
                issue,
                plan,
                execution,
            } => self.finding_closed(issue, *plan, *execution, &mut out, &mut workflows),
            Event::Moved { issue, stage } => {
                if !matches!(stage, Stage::New | Stage::Ready) {
                    return out;
                }
                self.cancel_command(issue, at);
                self.apply_move(issue, *stage, &mut out);
                if *stage == Stage::New
                    && let Some(i) = self.issues.get_mut(issue)
                    && i.plan.is_none()
                {
                    i.publication.comparing = false;
                    self.plan_changed(issue, &mut out);
                }
            }
            Event::Resumed => {
                self.held = false;
                self.held_since = None;
            }
            Event::MilestoneRunSet {
                project,
                milestone,
                action,
                until,
                until_stage,
            }
            | Event::MilestoneActionDue {
                project,
                milestone,
                action,
                until,
                until_stage,
            } => {
                if matches!(event, Event::MilestoneActionDue { .. })
                    && let Some(run) = self
                        .milestone_runs
                        .get_mut(&(project.clone(), milestone.clone()))
                {
                    run.pending.remove(action);
                }
                let limit = (*until, until_stage);
                for id in self.move_milestone(project, milestone, *action, limit, None) {
                    self.recheck_member(&id, &mut out, &mut workflows);
                }
            }
            Event::MilestoneActionSet {
                project,
                milestone,
                action,
                until,
                until_stage,
                at_ms,
            } => {
                let run = self
                    .milestone_runs
                    .entry((project.clone(), milestone.clone()))
                    .or_default();
                run.revision += 1;
                run.pending.insert(
                    *action,
                    crate::milestone_run::Pending {
                        at_ms: *at_ms,
                        until: *until,
                        until_stage: until_stage.clone(),
                    },
                );
            }
            Event::MilestoneActionCancelled {
                project,
                milestone,
                action,
            } => {
                if let Some(run) = self
                    .milestone_runs
                    .get_mut(&(project.clone(), milestone.clone()))
                {
                    run.pending.remove(action);
                    run.revision += 1;
                }
            }
            Event::ChannelChanged { project, channel } => {
                if self.projects.contains_key(project) {
                    match channel {
                        crate::model::Channel::Off => self.channels.remove(project),
                        state => self.channels.insert(project.clone(), *state),
                    };
                }
            }
            Event::AgentStoppedByPerson { agent } => {
                if let Some(a) = self.agents.get(agent)
                    && !self.person_stops.contains_key(agent)
                {
                    if a.discussion.is_none()
                        && let Some(issue) = &a.issue
                    {
                        if let Some(i) = self.issues.get_mut(issue) {
                            i.lose_recipient(a.role, "a person stopped the recipient");
                        }
                        self.stopped_issues
                            .entry(issue.clone())
                            .or_insert_with(|| agent.clone());
                    }
                    out.extend(self.stop_agent(agent));
                    self.person_stops.insert(agent.clone(), None);
                }
            }
            Event::DiscussionFailed { issue, request, .. } => {
                if let Some(i) = self.issues.get_mut(issue)
                    && i.selection.requests == *request
                    && i.selection
                        .start
                        .as_ref()
                        .is_some_and(|r| r.discussion.is_some())
                {
                    i.selection.start = None;
                }
                return out;
            }
            Event::StageStartRequested { issue, request } => {
                if let Some(i) = self.issues.get_mut(issue) {
                    if request
                        .command
                        .as_ref()
                        .is_some_and(|c| c.request != i.selection.requests + 1)
                    {
                        return out;
                    }
                    i.selection.requests += 1;
                    if request.recipient.is_some() {
                        i.tells_from = self.applied;
                    }
                    i.selection.start = Some(request.clone());
                    if request.discussion.is_some()
                        && let Some(role) = request.role
                    {
                        out.push(Effect::Discuss {
                            issue: issue.clone(),
                            role,
                            stage: request.stage.clone(),
                            request: i.selection.requests,
                        });
                        return out;
                    }
                    workflows.reopened(issue);
                    if i.selection.deferred.is_some() || !i.after_merge.is_empty() {
                        self.resume_workflow(issue, &mut out, &mut workflows);
                    } else if request.command.is_some()
                        && i.pending_command().is_none()
                        && i.stage != Stage::New
                    {
                        let def = workflows.definition(self, issue);
                        if let Some(stage) = def.stage_by_name(&request.stage)
                            && let Some(state) =
                                self.issues.get_mut(issue).and_then(|i| i.flow.as_mut())
                        {
                            def.queue_command(state, stage);
                        }
                    }
                    if request.review() {
                        let def = workflows.definition(self, issue);
                        let i = self.issues.get_mut(issue).unwrap();
                        if !i.preparation.session() {
                            if i.review_for(Some(&request.stage)).is_none()
                                && let Some(flow) = &mut i.flow
                            {
                                def.activate_reviews(flow, true);
                                i.sync_review();
                            }
                            if !request.inputs.is_empty() {
                                i.checks_ok = Some(true);
                            }
                            self.resume_checks(issue, &mut out, &mut workflows);
                        }
                    }
                    if request.merge() {
                        self.admit_merge(issue, &mut out);
                    }
                    self.offer_requested(issue, &mut out);
                }
            }
            Event::IssueStartedByPerson { issue } => {
                self.stopped_issues.remove(issue);
                if self
                    .issues
                    .get(issue)
                    .is_some_and(|i| i.selection.deferred.is_some() || !i.after_merge.is_empty())
                {
                    self.recheck_member(issue, &mut out, &mut workflows);
                }
            }
            Event::SlotRequested { slot, ticket } => {
                self.requests.insert(slot.clone(), *ticket);
                return out;
            }
            Event::SlotReleased { slot, ticket } => {
                if self.requests.get(slot) == Some(ticket) {
                    self.requests.remove(slot);
                }
                if slot.command {
                    return out;
                }
            }
            Event::SlotGranted { slot, ticket } => {
                if let Some(n) = ticket {
                    self.grants.insert(slot.clone(), *n);
                } else {
                    self.grants.remove(slot);
                }
                return out;
            }
            Event::MachineSet { machine, limits } => {
                if *limits == crate::machine::Limits::default() {
                    self.slots.remove(machine);
                } else {
                    self.slots.insert(machine.clone(), limits.clone());
                }
                if let Some(n) = limits.disk_free_min {
                    self.disk_limits.insert(machine.clone(), n);
                } else {
                    self.disk_limits.remove(machine);
                }
            }
            Event::Retried { .. } | Event::Deployed { .. } | Event::Verified { .. } => {}
            Event::AnalysisStarted { .. }
            | Event::Analysed { .. }
            | Event::AnalysisEnded { .. }
            | Event::TrendsRead { .. }
            | Event::Offered { .. }
            | Event::OfferingReplayStarted { .. }
            | Event::OfferingCheckStarted { .. }
            | Event::OfferingChecked { .. }
            | Event::OfferingReplayed { .. }
            | Event::OfferingHoldoutReplayed { .. }
            | Event::OfferingReplayLost { .. }
            | Event::OfferingJudged { .. }
            | Event::OfferingSettled { .. }
            | Event::OfferingLessonSent { .. }
            | Event::OfferingLessonFailed { .. }
            | Event::OfferingOverturned { .. } => self.apply_offering(event, &mut out),
        }
        match event {
            Event::ProjectFileRead { project, .. } | Event::ProjectAdded { project, .. } => {
                self.expire_changed_commands(project, &mut out, &mut workflows);
                self.schedule_inputs(project, at)
            }
            Event::SettingSet {
                scope: Scope::Project(project),
                key,
                ..
            }
            | Event::SettingUnset {
                scope: Scope::Project(project),
                key,
                ..
            } if key == crate::flow::FLOW_SETTING => {
                self.expire_changed_commands(project, &mut out, &mut workflows);
                self.schedule_inputs(project, at)
            }
            _ => {}
        }
        if matches!(
            event,
            Event::IssueFiled { .. } | Event::ExperimentStarted { .. } | Event::AgentStarted { .. }
        ) {
            self.apply_offering(event, &mut out);
        }
        if matches!(
            event,
            Event::PlanWritten { .. }
                | Event::PlanCompared { .. }
                | Event::Merged { .. }
                | Event::FindingClosed { .. }
                | Event::IssueSynced { closed: true, .. }
                | Event::AfterMergeRan { passed: true, .. }
        ) || (matches!(event, Event::AfterMergeRan { .. })
            && out.iter().any(|e| matches!(e, Effect::Close { .. })))
        {
            self.finish_pieces(&mut out);
        }
        if matches!(event, Event::Resumed | Event::GroupCreated { .. }) && !self.held {
            let waiting: Vec<_> = self
                .issues
                .values()
                .filter(|i| i.selection.deferred.is_some() || !i.after_merge.is_empty())
                .map(|i| i.id.clone())
                .collect();
            for id in waiting {
                self.recheck_member(&id, &mut out, &mut workflows);
            }
        }
        if let Event::PullRequestReady { issue, .. }
        | Event::PullHead { issue, .. }
        | Event::ReviewWorkFinished { issue, .. }
        | Event::BugTestRan { issue, .. } = event
        {
            self.offer_due_review(issue, &mut out, &mut workflows);
        }
        if let Event::ChecksFinished { issue, .. } = event
            && self
                .issues
                .get(issue)
                .is_some_and(|i| i.review_request().is_some())
            && out.iter().any(|e| matches!(e, Effect::StartReview { .. }))
        {
            self.offer_requested(issue, &mut out);
        }
        self.update_requests(event, &out, &mut workflows);
        let mut closed: BTreeSet<_> = out
            .iter()
            .filter_map(|e| match e {
                Effect::Close { issue } => Some(issue.clone()),
                _ => None,
            })
            .collect();
        if let Event::IssueSynced {
            issue,
            closed: true,
            ..
        }
        | Event::FindingClosed { issue, .. } = event
        {
            closed.insert(issue.clone());
        }
        for id in closed {
            if self.issues.get(&id).is_some_and(|i| i.stage == Stage::Done) {
                self.plan_changed(&id, &mut out);
            }
        }
        if let crate::Stream::Issue(id) = self.stream(event)
            && (self.issue_flows_enabled()
                || !self.workflows.is_empty()
                || self.cutoff(&id).is_some())
        {
            self.defer_transition(&id, event, &out, &mut workflows);
            self.select_executions(&id, false, &mut workflows);
            if self.issue_flows_enabled() {
                self.enter_fix(&id, &mut workflows);
            }
            self.bind_merge_request(&id);
        }
        self.settle_merge_checks_in(&mut out, &mut workflows);
        self.settle_findings(&mut out, &mut workflows);
        self.record_probe_start(event);
        self.bind_quota_probe(event);
        out.retain(|e| {
            workflows.permits(self, e)
                && !self.waits_for_scope(e)
                && !self.waits_for_person(e)
                && !self.waits_for_unassigned(e)
                && !self.waits_for_disk(e)
                && !self.waits_for_slot(e)
                && !self.waits_for_preparation(e)
                && !self.waits_for_bug_test(e)
        });
        let mut out = self.retarget(out);
        out.retain(|e| !self.waits_for_outage(e));
        let mut out = self.handing_over(out);
        self.follow_scope();
        out.extend(self.drop_released());
        out.extend(self.drop_left());
        let due = self.switch_backs_due();
        out.extend(
            due.difference(&due_before)
                .filter_map(|f| self.folders.get(f))
                .map(Self::switch_back),
        );
        let placed = self.place_agents(&mut workflows);
        out.extend(
            placed
                .into_iter()
                .filter(|e| !self.waits_for_disk(e) && !self.waits_for_outage(e)),
        );
        let done_after = self.done_in_case_projects();
        for (project, n) in done_after {
            if done_before.get(&project).is_some_and(|before| n > *before)
                && let Some(p) = self.case_projects.get_mut(&project)
            {
                p.listed_ms = None;
            }
        }
        if let Event::StageStartRequested { issue, .. } = event
            && let Some(i) = self.issues.get_mut(issue)
            && let Some(request) = &mut i.selection.start
            && !request.review()
        {
            if !request.merge() {
                request.execution = i.flow.as_ref().map_or(0, |f| f.generation);
            }
            request.round = i.round;
        }
        self.loop_steps(at, event, stage, &mut workflows);
        self.run_commands_in(at, &mut out, &mut workflows);
        out.retain(|e| {
            workflows.permits(self, e)
                && self.acts_on(e)
                && !self.waits_for_slot(e)
                && !self.command_blocks(e)
                && (!matches!(e, Effect::RunStage { .. })
                    || (!self.waits_for_disk(e) && !self.waits_for_outage(e)))
        });
        out
    }

    pub(crate) fn finish_pieces(&mut self, out: &mut Vec<Effect>) {
        loop {
            let finished: Vec<IssueId> = self
                .issues
                .values()
                .filter(|i| {
                    i.stage == Stage::Ready && !i.publication.comparing && !i.pieces.is_empty()
                })
                .filter(|i| {
                    i.pieces
                        .iter()
                        .all(|id| self.issues.get(id).is_some_and(|p| p.stage == Stage::Done))
                })
                .map(|i| i.id.clone())
                .collect();
            if finished.is_empty() {
                break;
            }
            for id in finished {
                if let Some(i) = self.issues.get_mut(&id) {
                    i.close_peers("issue closed");
                    i.stage = Stage::Done;
                    i.closed_by_loop = true;
                }
                out.push(Effect::Close { issue: id.clone() });
                out.extend(self.stop(&id, &[Role::Refiner]));
            }
        }
    }

    /// How many issues are done in each project with eval cases, read from that
    /// project's own range of the issues.
    fn done_in_case_projects(&self) -> BTreeMap<ProjectId, usize> {
        self.case_projects
            .keys()
            .map(|project| {
                let done = self
                    .issues
                    .range(IssueId::new(project.0.as_str(), "")..)
                    .take_while(|(id, _)| &id.project == project)
                    .filter(|(_, i)| i.stage == Stage::Done)
                    .count();
                (project.clone(), done)
            })
            .collect()
    }

    /// Asks, once, for the removal of the issue worktree ([`Folder::work`]) of each
    /// worktree folder no issue holds and no agent that held it still runs in.
    fn drop_released(&mut self) -> Vec<Effect> {
        if !self
            .folders
            .values()
            .any(|f| f.work.is_some() && f.holder.is_none() && f.removing.is_none())
        {
            return Vec::new();
        }
        let in_use: BTreeSet<FolderId> = self.in_use().into_iter().cloned().collect();
        let mut out = Vec::new();
        for f in self
            .folders
            .values_mut()
            .filter(|f| f.holder.is_none() && f.removing.is_none() && !in_use.contains(&f.id))
        {
            if let (Some(path), FolderKind::Worktree { checkout }) = (&f.work, &f.kind) {
                let removal = crate::model::Removal {
                    machine: f.machine.clone(),
                    checkout: checkout.clone(),
                    path: path.clone(),
                };
                out.push(Self::removal(f, &removal));
                f.removing = Some(removal);
            }
        }
        out
    }

    /// Takes out each folder, group and project the configuration no longer lists
    /// once nothing holds it, and asks for a leaving worktree's removal. A project
    /// that goes is kept in [`World::gone`].
    fn drop_left(&mut self) -> Vec<Effect> {
        let leaving = self.folders.values().any(|f| f.leaving)
            || self.groups.values().any(|g| g.leaving)
            || self.projects.values().any(|p| p.leaving);
        if !leaving {
            return Vec::new();
        }
        let in_use: BTreeSet<FolderId> = self.in_use().into_iter().cloned().collect();
        let readers_kept: BTreeSet<FolderId> = self
            .folders
            .values()
            .filter(|f| {
                f.leaving
                    && !self.checkout_listed(f)
                    && self.readers_folder_in_use(&f.project, &f.machine, None)
            })
            .map(|f| f.id.clone())
            .collect();
        let mut out = Vec::new();
        let mut gone = Vec::new();
        let mut freed: BTreeSet<(ProjectId, MachineId, String)> = BTreeSet::new();
        for f in self.folders.values_mut().filter(|f| {
            f.leaving
                && f.holder.is_none()
                && f.removing.is_none()
                && !in_use.contains(&f.id)
                && !readers_kept.contains(&f.id)
        }) {
            let checkout = match &f.kind {
                FolderKind::Worktree { checkout } => Some(checkout.clone()),
                FolderKind::Main => Some(f.path.clone()),
                FolderKind::Clone => None,
            };
            if let Some(c) = checkout {
                freed.insert((f.project.clone(), f.machine.clone(), c));
            }
            match &f.kind {
                FolderKind::Worktree { checkout } => {
                    let removal = crate::model::Removal {
                        machine: f.machine.clone(),
                        checkout: checkout.clone(),
                        path: f.path.clone(),
                    };
                    out.push(Self::removal(f, &removal));
                    f.removing = Some(removal);
                }
                _ => gone.push(f.id.clone()),
            }
        }
        for id in gone {
            self.folders.remove(&id);
        }
        if self.readers.is_some() {
            for (project, machine, checkout) in freed {
                if self.checkout_path_listed(&project, &machine, &checkout) {
                    continue;
                }
                let path = self.readers_folder_in(&project, &checkout);
                out.push(Effect::RemoveReaders {
                    project,
                    machine,
                    checkout,
                    path: path.to_string_lossy().into_owned(),
                });
            }
        }
        let listed = |p: &ProjectId| self.projects.get(p).is_some_and(|p| !p.leaving);
        let given_up: Vec<FolderId> = self
            .folders
            .values()
            .filter(|f| f.leaving && f.removing.is_some() && !listed(&f.project))
            .map(|f| f.id.clone())
            .collect();
        for id in given_up {
            self.folders.remove(&id);
        }
        let gone: Vec<GroupId> = self
            .groups
            .values()
            .filter(|g| g.leaving)
            .filter(|g| {
                !self.issues.values().any(|i| {
                    i.group.as_ref() == Some(&g.id) && !matches!(i.stage, Stage::New | Stage::Done)
                })
            })
            .filter(|g| {
                !self
                    .agents
                    .values()
                    .any(|a| a.group == g.id && a.state != AgentState::Ended)
            })
            .filter(|g| {
                !self
                    .investigations
                    .get(&g.id)
                    .is_some_and(Investigation::running)
            })
            .map(|g| g.id.clone())
            .collect();
        for g in gone {
            self.groups.remove(&g);
        }
        let gone: Vec<ProjectId> = self
            .projects
            .values()
            .filter(|p| p.leaving)
            .filter(|p| {
                !self
                    .schedule_runs
                    .values()
                    .any(|e| e.window.project == p.id && !e.cleaned)
                    && !self.warm.iter().any(|((project, _), w)| {
                        *project == p.id && w.session.as_ref().is_some_and(|s| s.live())
                    })
            })
            .filter(|p| {
                !self.issues.values().any(|i| {
                    i.after_merge.contains(&p.id)
                        || (i.id.project == p.id
                            && !matches!(i.stage, Stage::New | Stage::Ready | Stage::Done))
                })
            })
            .map(|p| p.id.clone())
            .collect();
        for p in gone {
            if let Some(left) = self.projects.remove(&p) {
                self.milestone_runs.retain(|(project, _), _| *project != p);
                self.warm.retain(|(project, _), _| *project != p);
                self.fork_failures.retain(|id, _| id.project != p);
                self.schedule_plans.remove(&p);
                self.schedule_queues.remove(&p);
                self.schedule_runs.retain(|(project, _), _| project != &p);
                self.schedule_reports
                    .retain(|(project, _, _), _| project != &p);
                self.order_bodies.retain(|(project, _), _| *project != p);
                self.order_lists.retain(|(project, _), _| *project != p);
                self.gone.insert(p.clone(), left);
            }
            self.settings.retain(|key, entry| {
                let remove = entry.by == FILE
                    && matches!(&key.0,
                        Scope::Project(id) | Scope::Milestone { of: id, .. } if *id == p
                    );
                if remove {
                    *self.setting_revisions.entry(key.clone()).or_default() += 1;
                }
                !remove
            });
            self.milestones.remove(&p);
            self.channels.remove(&p);
            self.issues
                .retain(|id, i| id.project != p || i.stage == Stage::Done);
            self.stopped_issues
                .retain(|id, _| id.project != p || self.issues.contains_key(id));
            self.project_files.remove(&p);
            self.merge_commands.remove(&p);
            self.ignored_keys.remove(&p);
        }
        out.retain(|_| true);
        out
    }

    /// Where `issue`'s own worktree is made in worktree folder `folder`, and the
    /// branch it is on, as the issue's project says ([`crate::flow::Facts::worktree`]);
    /// none for any other kind of folder.
    pub fn worktree_for(&self, folder: &FolderId, issue: &IssueId) -> Option<(String, String)> {
        let f = self.folders.get(folder)?;
        let FolderKind::Worktree { checkout } = &f.kind else {
            return None;
        };
        let (flow, _, _) = self.flow_of(&f.project);
        let (path, branch) = flow
            .facts
            .worktree(std::path::Path::new(checkout), &issue.key);
        Some((
            path.to_string_lossy().into_owned(),
            self.issue_branch(issue, &f.project, branch),
        ))
    }

    pub fn issue_branch(&self, issue: &IssueId, project: &ProjectId, template: String) -> String {
        let Some(i) = self.issues.get(issue) else {
            return template;
        };
        i.branches
            .get(project)
            .filter(|_| {
                i.pulls.contains_key(project)
                    && !i.merged.contains(project)
                    && !i.fork_pulls.contains(project)
            })
            .into_iter()
            .chain(i.open_pull_branches.get(project).into_iter().flatten())
            .chain(i.linked_branches.get(project).into_iter().flatten())
            .find(|name| !name.is_empty())
            .cloned()
            .unwrap_or(template)
    }

    /// The folder issue worktrees of `project` are made in, in the checkout at
    /// `checkout`, as its stage file says.
    pub fn worktrees_root(&self, project: &ProjectId, checkout: &str) -> String {
        let (flow, _, _) = self.flow_of(project);
        let folder = flow.facts.or_defaults().worktrees.unwrap_or_default();
        std::path::Path::new(checkout)
            .join(folder)
            .to_string_lossy()
            .into_owned()
    }

    /// The effect that removes `folder`'s worktree as `removal` recorded it.
    fn removal(folder: &Folder, removal: &crate::model::Removal) -> Effect {
        Effect::RemoveWorktree {
            folder: folder.id.clone(),
            project: folder.project.clone(),
            machine: removal.machine.clone(),
            checkout: removal.checkout.clone(),
            path: removal.path.clone(),
        }
    }

    /// The removal of each worktree whose removal is not yet reported done, in
    /// folder order. It is asked for while the daemon is held too.
    fn removals_again(&self) -> Vec<Effect> {
        self.folders
            .values()
            .filter_map(|f| f.removing.as_ref().map(|r| Self::removal(f, r)))
            .collect()
    }

    /// The main folders whose switch back is owed and may run now: no issue
    /// holds them and no agent that held them runs ([`Self::in_use`]).
    fn switch_backs_due(&self) -> BTreeSet<FolderId> {
        if self.folders.values().all(|f| f.switch_back.is_none()) {
            return BTreeSet::new();
        }
        let in_use = self.in_use();
        self.folders
            .values()
            .filter(|f| f.switch_back.is_some() && f.holder.is_none() && !in_use.contains(&f.id))
            .map(|f| f.id.clone())
            .collect()
    }

    /// The effect that switches `folder` back to its default branch.
    fn switch_back(folder: &Folder) -> Effect {
        Effect::SwitchBack {
            machine: folder.machine.clone(),
            path: folder.path.clone(),
        }
    }

    /// The switch back of each main folder that owes one and may run now
    /// ([`Self::switch_backs_due`]), in folder order. It is asked for while the
    /// daemon is held too.
    fn switch_backs_again(&self) -> Vec<Effect> {
        self.switch_backs_due()
            .iter()
            .filter_map(|f| self.folders.get(f))
            .map(Self::switch_back)
            .collect()
    }

    /// Whether the configuration no longer lists the project `issue` is of.
    pub(crate) fn project_leaving(&self, issue: &Issue) -> bool {
        self.projects
            .get(&issue.id.project)
            .is_some_and(|p| p.leaving)
    }

    /// The repositories an issue changes, in the order they merge: its own
    /// project; or for an issue of an area, the repositories its plan names, else
    /// the area's first.
    pub fn repos_of(&self, issue: &Issue) -> Vec<ProjectId> {
        if self.projects.contains_key(&issue.id.project) {
            return vec![issue.id.project.clone()];
        }
        let mut repos: Vec<ProjectId> = Vec::new();
        for r in issue.plan.iter().flat_map(|p| p.repos.iter()) {
            if !repos.contains(r) {
                repos.push(r.clone());
            }
        }
        if repos.is_empty() {
            repos.push(
                self.areas
                    .get(&issue.id.project)
                    .and_then(|a| a.projects.first())
                    .unwrap_or(&issue.id.project)
                    .clone(),
            );
        }
        repos
    }

    /// Whether an issue changes several repositories ([`Self::repos_of`]). Its
    /// reviewer is told so, and a review point that starts with one of them
    /// names the repository it is about.
    pub fn changes_several(&self, issue: &Issue) -> bool {
        self.repos_of(issue).len() > 1
    }

    /// An issue's pull requests by repository, in the order they merge; one for a
    /// repository it no longer names comes after those.
    pub(crate) fn pulls_of<'a>(&self, issue: &'a Issue) -> Vec<(&'a ProjectId, &'a String)> {
        let repos = self.repos_of(issue);
        let mut pulls: Vec<_> = issue.pulls.iter().collect();
        pulls.sort_by_key(|(r, _)| repos.iter().position(|x| x == *r).unwrap_or(repos.len()));
        pulls
    }

    /// An issue's pull requests as an agent is told of them, each with where to
    /// open it, in the order they merge. One a person closed is given in its
    /// repository's place, as closed.
    pub fn pulled(&self, issue: &Issue) -> Vec<brief::Pulled> {
        let order = self.repos_of(issue);
        let several = self.changes_several(issue);
        order
            .iter()
            .chain(issue.pulls.keys().filter(|r| !order.contains(r)))
            .chain(
                issue
                    .closed
                    .keys()
                    .filter(|r| !order.contains(r) && !issue.pulls.contains_key(*r)),
            )
            .filter_map(|r| {
                let repo = self
                    .projects
                    .get(r)
                    .map_or_else(String::new, |p| p.repo.clone());
                if let Some(number) = issue.pulls.get(r) {
                    return Some(brief::Pulled {
                        project: r.clone(),
                        repo,
                        number: number.clone(),
                        merged: issue.merged.contains(r),
                        branch: issue
                            .branches
                            .get(r)
                            .filter(|_| !issue.fork_pulls.contains(r))
                            .cloned(),
                        closed: false,
                        several,
                    });
                }
                let closed = issue.closed.get(r)?;
                Some(brief::Pulled {
                    project: r.clone(),
                    repo,
                    number: closed.number.clone(),
                    merged: false,
                    branch: closed.branch.clone(),
                    closed: true,
                    several,
                })
            })
            .collect()
    }

    /// The repository an issue is worked in: its first.
    pub fn repo_of(&self, issue: &Issue) -> Option<&Project> {
        self.repos_of(issue)
            .first()
            .and_then(|id| self.projects.get(id))
    }

    /// The repositories of the area an issue comes from; empty for a project's issue.
    pub(crate) fn area_repos(&self, issue: &IssueId) -> Vec<ProjectId> {
        self.areas
            .get(&issue.project)
            .map(|a| a.projects.clone())
            .unwrap_or_default()
    }

    /// The tracker's name for where an issue comes from: its project's or its area's.
    pub fn source_name(&self, issue: &IssueId) -> Option<&str> {
        self.projects
            .get(&issue.project)
            .map(|p| p.name.as_str())
            .or_else(|| {
                self.areas
                    .get(&issue.project)
                    .map(|a| a.tracker_name.as_str())
            })
    }

    /// Resolves `project` or an area with its own tracker to `(tracker, OWNER/NAME)`.
    pub fn tracker_repo(&self, project: &ProjectId) -> Result<(String, String), String> {
        let resolved = if let Some(p) = self.projects.get(project) {
            if !p.tracker.is_empty() && !p.name.is_empty() {
                Some((p.tracker.clone(), p.name.clone()))
            } else {
                self.areas
                    .values()
                    .find(|a| {
                        a.projects.contains(&p.id)
                            && !a.tracker.is_empty()
                            && !a.tracker_name.is_empty()
                    })
                    .map(|a| (a.tracker.clone(), a.tracker_name.clone()))
            }
        } else if let Some(a) = self.areas.get(project) {
            (!a.tracker.is_empty() && !a.tracker_name.is_empty())
                .then(|| (a.tracker.clone(), a.tracker_name.clone()))
        } else {
            let mut known: Vec<String> = self
                .projects
                .keys()
                .chain(self.areas.keys())
                .map(ToString::to_string)
                .collect();
            known.sort();
            known.dedup();
            return Err(format!(
                "there is no project {project}; the projects are: {}",
                if known.is_empty() {
                    "none".to_string()
                } else {
                    known.join(", ")
                }
            ));
        };
        let Some((tracker, name)) = resolved else {
            return Err(format!("project {project} has no tracker repository"));
        };
        if let Some(why) = crate::write::repo_refusal(&format!("{tracker}:{name}")) {
            return Err(format!("project {project}'s tracker repository: {why}"));
        }
        Ok((tracker, name))
    }

    /// Whether `agent`'s issue waits on it to finish its step: a refiner while refining, an author
    /// while worked on, a reviewer that heard its round, an arbiter with the arbiter, an investigator
    /// until done; never once approved, over for good ([`Self::over_for_good`]), paused, stopped or taken off by a person, or for an investigator while the daemon is held.
    pub fn waiting_on(&self, agent: &Agent) -> bool {
        if agent.by_person && !agent.unassigned {
            return false;
        }
        if self.person_stops.contains_key(&agent.id) {
            return false;
        }
        if agent.unassigned {
            return false;
        }
        if self.held
            && agent
                .issue
                .as_ref()
                .and_then(|id| self.issues.get(id))
                .is_none_or(|i| self.paused(i))
        {
            return false;
        }
        if self.investigates(agent) || self.analyses_for(agent) {
            return true;
        }
        let Some(i) = agent.issue.as_ref().and_then(|id| self.issues.get(id)) else {
            return false;
        };
        if i.preparing().is_some() && agent.role == Role::Author {
            return false;
        }
        if self.over_for_good(agent) {
            return false;
        }
        if !self.agent_is_active_for_stage(agent, i) {
            return false;
        }
        if !self.needs(i, agent.role) {
            return false;
        }
        if agent.role == Role::Arbiter && i.stage != Stage::Done && i.open_question().is_some() {
            return true;
        }
        match (i.stage, agent.role) {
            (Stage::Refining, Role::Refiner) | (Stage::Working, Role::Author) => true,
            (Stage::Fixing { .. }, Role::Author) => i.told || !self.paused(i),
            (Stage::InReview { .. }, Role::Author) if i.fixing_in_review() => {
                i.told || !self.paused(i)
            }
            (_, Role::Arbiter) if i.accepts_reviews() => {
                !i.review_ok
                    && !self.decisions.values().any(|d| {
                        d.issue == i.id
                            && d.by == agent.id
                            && matches!(d.kind, DecisionKind::Ruling { .. })
                    })
            }
            (_, Role::Reviewer) if i.accepts_reviews() => {
                if let Some(rev) = i.review_for(agent.stage.as_deref()) {
                    let seat = agent.seat.as_deref();
                    if seat.is_some_and(|s| rev.seat_done(s)) || rev.arbitrating {
                        return false;
                    }
                    let told = seat.map_or(i.told, |s| rev.seat_told(s));
                    return (rev.pre_worktree || !i.fixing_in_review()) && told && !i.review_ok;
                }
                i.to_tell() == Some(Role::Reviewer) && i.told && !i.review_ok
            }
            _ => false,
        }
    }

    /// Whether `agent` belongs to `i`'s active flow execution when stage tracking is present.
    pub fn agent_is_active_for_stage(&self, agent: &Agent, i: &Issue) -> bool {
        if agent.discussion.is_some() {
            return false;
        }
        let Some(flow) = i.flow.as_ref() else {
            return true;
        };
        if agent.called
            && agent.role == Role::Refiner
            && i.stage != Stage::Done
            && !self.before_move(agent)
            && !self.needs(i, agent.role)
        {
            return true;
        }
        if agent.role == Role::Arbiter && i.stage != Stage::Done && i.open_question().is_some() {
            return agent.stage.as_deref().and_then(|s| flow.execution(s)) == agent.execution;
        }
        let Some(exec) = agent.execution else {
            return match agent.role {
                Role::Reviewer | Role::Arbiter => false,
                Role::Refiner => flow.generation == 1,
                _ => true,
            };
        };
        match agent.role {
            Role::Reviewer => i.review_for(agent.stage.as_deref()).is_some_and(|rev| {
                rev.generation == exec
                    && agent.stage.as_deref() == Some(rev.stage.as_str())
                    && agent
                        .seat
                        .as_deref()
                        .is_some_and(|s| rev.seats.iter().any(|r| r == s))
            }),
            Role::Arbiter => {
                i.accepts_reviews()
                    && i.review_for(agent.stage.as_deref()).is_some_and(|rev| {
                        rev.arbitrating
                            && rev.generation == exec
                            && agent.stage.as_deref() == Some(rev.stage.as_str())
                    })
            }
            Role::Refiner => i.stage == Stage::Refining && flow.generation == exec,
            Role::Author => {
                !i.in_pre_worktree_review()
                    && i.stage != Stage::Refining
                    && agent
                        .held
                        .iter()
                        .all(|f| i.folder.as_ref() == Some(f) || i.other_folders.contains(f))
            }
            Role::Investigator | Role::Analyst => true,
        }
    }

    /// The running agent of `role` on `issue` matching optional `stage` and `seat`.
    pub fn running_for(
        &self,
        issue: &IssueId,
        role: Role,
        stage: Option<&str>,
        seat: Option<&str>,
    ) -> Option<&Agent> {
        if stage.is_none() && seat.is_none() {
            return self.running(issue, role);
        }
        let active_gen = self
            .issues
            .get(issue)
            .and_then(|i| i.flow.as_ref())
            .and_then(|f| f.execution(stage.unwrap_or(&f.stage)));
        self.agents
            .values()
            .filter(|a| {
                a.role == role
                    && a.works_on(issue)
                    && !self.before_move(a)
                    && a.discussion.is_none()
                    && (stage.is_none() || a.stage.as_deref() == stage)
                    && (seat.is_none() || a.seat.as_deref() == seat)
                    && active_gen.is_some_and(|g| a.execution == Some(g))
            })
            .max_by_key(|a| a.started)
    }

    /// Whether an unassigned agent of `role` for `(stage, seat)` is still stopping.
    pub fn stopping_for(
        &self,
        issue: &IssueId,
        role: Role,
        stage: Option<&str>,
        seat: Option<&str>,
    ) -> bool {
        self.agents.values().any(|a| {
            a.issue.as_ref() == Some(issue)
                && a.role == role
                && a.unassigned
                && a.state != AgentState::Ended
                && (stage.is_none() || a.stage.as_deref() == stage)
                && (seat.is_none() || a.seat.as_deref() == seat)
        })
    }

    /// Whether the code review seat's reviewer of an earlier execution still runs
    /// and may be resumed once it has ended ([`Self::carries_over`]).
    pub(crate) fn reviewer_stopping(&self, issue: &IssueId, stage: &str, seat: &str) -> bool {
        let Some(i) = self.issues.get(issue) else {
            return false;
        };
        let Some(review) = i.review_for(Some(stage)).filter(|r| !r.pre_worktree) else {
            return false;
        };
        self.agents.values().any(|a| {
            a.role == Role::Reviewer
                && a.works_on(issue)
                && !a.by_person
                && a.stage.as_deref() == Some(stage)
                && a.seat.as_deref() == Some(seat)
                && a.execution != Some(review.generation)
                && !self.before_move(a)
                && self.carries_over(a, i)
        })
    }

    /// Whether the code reviewer `agent` may be resumed in a later execution of its
    /// stage: its session gave no verdict, or the stage's latest review approved.
    fn carries_over(&self, agent: &Agent, i: &Issue) -> bool {
        !self.session_judged(agent, &i.id)
            || i.latest_review(agent.stage.as_deref())
                .is_none_or(|r| r.approve)
    }

    /// Whether the session `agent` runs gave a verdict on `issue` in its stage, under
    /// this agent or one it was resumed from.
    pub(crate) fn session_judged(&self, agent: &Agent, issue: &IssueId) -> bool {
        self.steps_on(issue).any(|s| {
            let Some(run) = &s.by_loop else { return false };
            run.verdict.is_some()
                && agent.stage.as_ref().is_none_or(|stage| s.stage == *stage)
                && (run.agent.as_ref() == Some(&agent.id)
                    || agent.session_id.is_some() && s.session == agent.session_id)
        })
    }

    /// The next configured reviewer seat that still needs an agent started on `issue`.
    pub fn next_unstarted_seat(
        &self,
        issue: &IssueId,
        exclude: &[&str],
    ) -> Option<(String, u32, String)> {
        self.next_seat_where(issue, |_, _, seat| !exclude.contains(&seat))
    }

    /// The first seat a reviewer may start in now that is `available`.
    pub fn next_seat_where(
        &self,
        issue: &IssueId,
        available: impl Fn(&str, u32, &str) -> bool,
    ) -> Option<(String, u32, String)> {
        self.open_seat(issue, |stage, execution, seat| {
            available(stage, execution, seat) && !self.reviewer_stopping(issue, stage, seat)
        })
    }

    /// The first `available` seat with no verdict and no reviewer of its execution,
    /// also while the session of an earlier execution still runs.
    pub(crate) fn open_seat(
        &self,
        issue: &IssueId,
        available: impl Fn(&str, u32, &str) -> bool,
    ) -> Option<(String, u32, String)> {
        let i = self.issues.get(issue)?;
        let mut pass = crate::workflow::Pass::default();
        let def = pass.flow(self, issue);
        let plan_only = !i.code_review_open() && i.active_reviews().any(|r| r.pre_worktree);
        i.active_reviews()
            .filter(|r| {
                !r.arbitrating
                    && (!plan_only || r.pre_worktree)
                    && def.is_none_or(|f| f.control.allows(&r.stage))
            })
            .find_map(|rev| {
                rev.seats
                    .iter()
                    .find(|seat| {
                        i.review_request()
                            .is_none_or(|r| r.targets(&rev.stage, rev.generation, Some(seat)))
                            && self
                                .seat_starts_ok(issue, Role::Reviewer, Some(&rev.stage), Some(seat))
                                .is_ok()
                            && available(&rev.stage, rev.generation, seat)
                            && !rev.seat_done(seat)
                            && self
                                .running_for(issue, Role::Reviewer, Some(&rev.stage), Some(seat))
                                .is_none()
                            && !self.stopping_for(
                                issue,
                                Role::Reviewer,
                                Some(&rev.stage),
                                Some(seat),
                            )
                    })
                    .map(|seat| (rev.stage.clone(), rev.generation, seat.clone()))
            })
    }

    /// Checks ordinary and lost-program start budgets scoped to `(issue, role, stage, seat)`.
    pub(crate) fn seat_starts_ok(
        &self,
        issue: &IssueId,
        role: Role,
        stage: Option<&str>,
        seat: Option<&str>,
    ) -> Result<(), String> {
        let of_role: Vec<&Agent> = self
            .agents
            .values()
            .filter(|a| {
                a.issue.as_ref() == Some(issue)
                    && a.role == role
                    && !self.before_move(a)
                    && match (stage, seat) {
                        (Some(st), Some(se)) => {
                            a.stage.as_deref() == Some(st) && a.seat.as_deref() == Some(se)
                        }
                        (Some(st), None) => a.stage.as_deref() == Some(st),
                        _ => true,
                    }
            })
            .collect();
        let tried = of_role.iter().filter(|a| a.ended_waited_on).count();
        let lost = of_role.iter().filter(|a| a.lost_waited_on).count();
        let starts = self.setting_number(issue, Some(role), "starts");
        let suffix = match (stage, seat) {
            (Some(st), Some(se)) => format!(" ({st}/{se})"),
            (Some(st), None) => format!(" ({st})"),
            _ => String::new(),
        };
        if tried as u64 >= starts {
            Err(format!(
                "{issue}: {tried} {}s{suffix} ended before it moved on; no more are started",
                role.name()
            ))
        } else if lost as u64 >= starts.saturating_mul(LOST_PER_START) {
            Err(format!(
                "{issue}: the programs of {lost} {}s{suffix} were lost before it moved on; no more are started",
                role.name()
            ))
        } else {
            Ok(())
        }
    }

    /// The agent of `role` working on `issue` whose session has not ended; the
    /// one started last when there are several. One started before a person moved
    /// the issue, or that a person took off it, is not working on it.
    pub fn running(&self, issue: &IssueId, role: Role) -> Option<&Agent> {
        let i = self.issues.get(issue);
        self.agents
            .values()
            .filter(|a| {
                a.role == role
                    && a.works_on(issue)
                    && !self.before_move(a)
                    && i.is_none_or(|iss| self.agent_is_active_for_stage(a, iss))
            })
            .max_by_key(|a| {
                let undecided = i
                    .and_then(|iss| iss.review_for(a.stage.as_deref()))
                    .and_then(|rev| a.seat.as_deref().map(|s| !rev.seat_done(s)))
                    .unwrap_or(true);
                (undecided, a.started)
            })
    }

    /// The agents each issue needs now and lacks (none for a paused, held or person-stopped issue),
    /// unheard messages, and stops, removals and switch backs owed. Gives up after `starts` agents of
    /// one role ended while the issue waited on them; lost programs count only toward [`LOST_PER_START`].
    pub fn missing(&self) -> Missing {
        let mut out = self.missing_without_outages();
        out.start
            .retain(|e| self.acts_on(e) && !self.waits_for_outage(e));
        out.start = self.handing_over(std::mem::take(&mut out.start));
        out
    }

    pub(crate) fn missing_without_outages(&self) -> Missing {
        let _graphs = crate::milestone_run::GraphPass::begin();
        let mut workflows = crate::workflow::Pass::default();
        let mut out = Missing {
            start: self.stops_again(),
            ..Missing::default()
        };
        out.start.extend(self.removals_again());
        out.start.extend(self.switch_backs_again());
        out.start.extend(self.briefs_again());
        self.deliveries_again(&mut out);
        out.start.extend(self.missing_investigators());
        out.start.extend(self.missing_analysts());
        out.start.extend(self.missing_warms());
        out.start.extend(self.missing_closes());
        out.start.extend(self.after_merge_again());
        out.start.extend(self.missing_cases());
        for i in self
            .issues
            .values()
            .filter(|i| i.publication.comparing && i.stage == Stage::Ready)
        {
            out.start.push(Effect::ComparePlan {
                issue: i.id.clone(),
                revision: i.publication.revision,
            });
        }
        self.missing_for(self.issues.values(), None, &mut workflows, &mut out);
        out.start.retain(|e| {
            workflows.permits(self, e)
                && !self.waits_for_person(e)
                && !self.waits_for_unassigned(e)
                && !self.waits_for_disk(e)
                && !self.waits_for_slot(e)
                && !self.waits_for_preparation(e)
                && !self.waits_for_bug_test(e)
        });
        for stop in self.idle_for_capacity() {
            if !out.start.contains(&stop) {
                out.start.push(stop);
            }
        }
        out.start = self.retarget(std::mem::take(&mut out.start));
        out
    }

    fn released_actions(
        &self,
        id: &IssueId,
        old: &crate::flow::Flow,
        pass: &mut crate::workflow::Pass,
        out: &mut Vec<Effect>,
    ) {
        let Some(i) = self.issues.get(id) else { return };
        if i.selection.deferred.is_some()
            || !i.after_merge.is_empty()
            || matches!(i.stage, Stage::New | Stage::Done)
            || out.iter().any(|e| {
                matches!(
                    e,
                    Effect::StartAgent { .. }
                        | Effect::StartReview { .. }
                        | Effect::RequestFix { .. }
                )
            })
        {
            return;
        }
        let mut due = Missing::default();
        self.missing_for(std::iter::once(i), Some(old), pass, &mut due);
        due.start.retain(|e| {
            !out.contains(e) && !matches!(e, Effect::RunStage { .. } | Effect::StopAgent { .. })
        });
        out.extend(due.start);
    }

    fn missing_for<'a>(
        &self,
        issues: impl Iterator<Item = &'a Issue>,
        previous: Option<&crate::flow::Flow>,
        workflows: &mut crate::workflow::Pass,
        out: &mut Missing,
    ) {
        for i in issues.filter(|i| !self.paused(i) && !self.move_blocked(i)) {
            if i.selection.deferred.is_some()
                || previous.is_some_and(|old| {
                    !old.blocks_next(i) && i.active_reviews().all(|r| old.control.allows(&r.stage))
                })
            {
                continue;
            }
            if i.review_request().is_some() {
                self.offer_requested(&i.id, &mut out.start);
                continue;
            }
            if let Some(prepare) = i.prepare_effect() {
                out.start.push(prepare);
                continue;
            }
            if i.pending_command().is_some() {
                if !self.stopped_issues.contains_key(&i.id)
                    && let Some(e) = i.command_effect()
                {
                    out.start.push(e);
                }
                if i.active_review().is_none() && !i.fixing_in_review() {
                    continue;
                }
            }
            if let Some(round) = self.bug_test_due(i)
                && !self.stopped_issues.contains_key(&i.id)
            {
                out.start.push(Effect::RunBugTest {
                    issue: i.id.clone(),
                    round,
                });
            }
            let id = i.id.clone();
            match i.stage {
                Stage::Merging
                    if !i.after_merge.is_empty()
                        && self
                            .repos_of(i)
                            .iter()
                            .all(|r| i.merged.contains(r) || !i.pulls.contains_key(r)) =>
                {
                    continue;
                }
                Stage::Merging if i.finding().is_some() => {
                    out.start.extend(self.close_again(i));
                    continue;
                }
                Stage::Merging if self.person_merges(&id) => {
                    continue;
                }
                Stage::Merging => {
                    out.start.extend(self.merge_action_in(i, workflows));
                    continue;
                }
                _ => {}
            }
            let Some(group) = i.group.clone() else {
                continue;
            };
            if i.accepts_reviews()
                && !i.review_ok
                && i.open_question().is_none()
                && i.active_review().is_some()
            {
                for rev in i.active_reviews() {
                    if previous.is_some_and(|old| old.control.allows(&rev.stage))
                        || workflows
                            .flow(self, &id)
                            .is_some_and(|def| !def.control.allows(&rev.stage))
                    {
                        continue;
                    }
                    let round = rev.round;
                    if rev.arbitrating {
                        if !self.stopped_issues.contains_key(&id)
                            && self
                                .running_for(&id, Role::Arbiter, Some(&rev.stage), None)
                                .is_none()
                            && !self.stopping_for(&id, Role::Arbiter, Some(&rev.stage), None)
                        {
                            match self.seat_starts_ok(&id, Role::Arbiter, Some(&rev.stage), None) {
                                Ok(()) => out.start.push(Effect::StartAgent {
                                    group: group.clone(),
                                    role: Role::Arbiter,
                                    issue: id.clone(),
                                    folder: None,
                                }),
                                Err(why) => out.given_up.push(why),
                            }
                        }
                        continue;
                    }
                    if !rev.pre_worktree && !i.code_review_open() {
                        continue;
                    }

                    for seat in &rev.seats {
                        if rev.seat_done(seat) {
                            continue;
                        }
                        if let Some(working) =
                            self.running_for(&i.id, Role::Reviewer, Some(&rev.stage), Some(seat))
                        {
                            if !rev.seat_told(seat) && !working.awaits_brief() {
                                out.start.push(Effect::StartReview {
                                    issue: i.id.clone(),
                                    round,
                                });
                            }
                            continue;
                        }
                        if self.stopped_issues.contains_key(&i.id)
                            || self.stopping_for(
                                &i.id,
                                Role::Reviewer,
                                Some(&rev.stage),
                                Some(seat),
                            )
                            || self.reviewer_stopping(&i.id, &rev.stage, seat)
                        {
                            continue;
                        }
                        match self.seat_starts_ok(
                            &i.id,
                            Role::Reviewer,
                            Some(&rev.stage),
                            Some(seat),
                        ) {
                            Err(why) => out.given_up.push(why),
                            Ok(()) => {
                                if rev.pre_worktree
                                    || rev.seats.len() > 1
                                    || i.flow.as_ref().is_some_and(|f| !f.siblings.is_empty())
                                {
                                    out.start.push(Effect::StartAgent {
                                        group: group.clone(),
                                        role: Role::Reviewer,
                                        issue: i.id.clone(),
                                        folder: None,
                                    });
                                } else {
                                    out.start.push(Effect::StartReview {
                                        issue: i.id.clone(),
                                        round,
                                    });
                                }
                            }
                        }
                    }
                }
                if !i.in_session() && !i.fixing_in_review() {
                    continue;
                }
            }
            let (role, effect) = match i.stage {
                stage
                    if i.open_question().is_some()
                        && stage != Stage::Done
                        && !matches!(stage, Stage::Arbitration { .. }) =>
                {
                    if self.running(&i.id, Role::Arbiter).is_some() {
                        continue;
                    }
                    (
                        Role::Arbiter,
                        Effect::StartAgent {
                            group,
                            role: Role::Arbiter,
                            issue: i.id.clone(),
                            folder: None,
                        },
                    )
                }
                Stage::Refining => (
                    Role::Refiner,
                    Effect::StartAgent {
                        group,
                        role: Role::Refiner,
                        issue: i.id.clone(),
                        folder: None,
                    },
                ),
                _ if matches!(i.stage, Stage::Working | Stage::Fixing { .. })
                    || i.fixing_in_review() =>
                {
                    let mut start = self.author_start(&group, &i.id);
                    if !matches!(start.as_slice(), [Effect::StartAgent { .. }]) {
                        if self.running(&i.id, Role::Author).is_none()
                            && !self.stopped_issues.contains_key(&i.id)
                            && !self.stopping(&i.id, Role::Author)
                        {
                            out.start.append(&mut start);
                        }
                        continue;
                    }
                    (Role::Author, start.remove(0))
                }
                Stage::InReview { .. } | Stage::Arbitration { .. } if i.review_ok => continue,
                Stage::InReview { .. } if !i.code_review_open() => continue,
                Stage::InReview { round } => (
                    Role::Reviewer,
                    Effect::StartReview {
                        issue: i.id.clone(),
                        round,
                    },
                ),
                Stage::Arbitration { .. } => (
                    Role::Arbiter,
                    Effect::StartAgent {
                        group,
                        role: Role::Arbiter,
                        issue: i.id.clone(),
                        folder: None,
                    },
                ),
                _ => continue,
            };
            if let Some(working) = self.running(&i.id, role) {
                if role == Role::Arbiter {
                    out.start.extend(
                        self.agents
                            .values()
                            .filter(|a| {
                                a.role == Role::Arbiter
                                    && a.works_on(&i.id)
                                    && (a.called || !self.waiting_on(a))
                                    && !self.person_stops.contains_key(&a.id)
                            })
                            .map(|a| Effect::StopAgent {
                                agent: a.id.clone(),
                            }),
                    );
                }
                if !i.told && !working.awaits_brief() && !self.replaced(working) {
                    match (i.to_tell(), i.stage) {
                        (Some(Role::Author | Role::Refiner), _) => {
                            out.start.push(Effect::RequestFix {
                                issue: i.id.clone(),
                                points: i.fix.clone(),
                            })
                        }
                        (Some(Role::Reviewer), Stage::InReview { round }) => {
                            out.start.push(Effect::StartReview {
                                issue: i.id.clone(),
                                round,
                            });
                        }
                        _ => {}
                    }
                }
                continue;
            }
            if self.stopped_issues.contains_key(&i.id) {
                continue;
            }
            if self.stopping(&i.id, role) {
                continue;
            }
            let stage_scope = i.flow.as_ref().map(|f| f.stage.as_str());
            match self.seat_starts_ok(&i.id, role, stage_scope, None) {
                Err(why) => out.given_up.push(why),
                Ok(()) => out.start.push(effect),
            }
        }
    }

    /// A stop for each agent that runs although its step is over for good
    /// ([`Self::over_for_good`]), or that a person stopped, in agent order. It is
    /// asked for on a paused issue too.
    fn stops_again(&self) -> Vec<Effect> {
        self.agents
            .values()
            .filter(|a| {
                a.state != AgentState::Ended
                    && (self.over_for_good(a) || self.person_stops.contains_key(&a.id))
            })
            .map(|a| Effect::StopAgent {
                agent: a.id.clone(),
            })
            .collect()
    }

    /// The agent a person stopped on `issue`, while no agent starts on it: the
    /// first stopped since a person last started it ([`World::stopped_issues`]).
    pub fn stopped_by(&self, issue: &IssueId) -> Option<&AgentId> {
        self.stopped_issues.get(issue)
    }

    /// When a person stopped `agent`, in milliseconds since 1970: `Some(None)`
    /// when the log does not say, and `None` when no person stopped it.
    pub fn person_stopped(&self, agent: &AgentId) -> Option<Option<u64>> {
        self.person_stops.get(agent).copied()
    }

    /// Whether `effect` would start an agent on an issue a person stopped an
    /// agent of, or tell something to an agent a person stopped; the loop drops
    /// such an effect.
    pub(crate) fn waits_for_person(&self, effect: &Effect) -> bool {
        let stopped = |issue: &IssueId, role: Role| match self.running(issue, role) {
            Some(a) => self.person_stops.contains_key(&a.id),
            None => self.stopped_issues.contains_key(issue),
        };
        match effect {
            Effect::StopAgent { agent } => {
                self.agents
                    .get(agent)
                    .is_some_and(|a| a.by_person && !a.unassigned)
                    && !self.person_stops.contains_key(agent)
            }
            Effect::PrepareReview { issue, .. } | Effect::StartAgent { issue, .. } => {
                self.stopped_issues.contains_key(issue)
            }
            Effect::StartReview { issue, .. } => stopped(issue, Role::Reviewer),
            Effect::Tell { agent, .. } => self.person_stops.contains_key(agent),
            Effect::RequestFix { issue, .. } => {
                let target = self
                    .issues
                    .get(issue)
                    .and_then(Issue::to_tell)
                    .unwrap_or(Role::Author);
                self.running(issue, target)
                    .is_some_and(|a| self.person_stops.contains_key(&a.id))
            }
            _ => false,
        }
    }

    /// Whether nothing will need `agent` again: its issue is done or back to new or ready, it started
    /// before a person last moved the issue, it is not the refiner of an issue being refined, it is a
    /// refiner whose plan is in, an author whose issue holds other folders, or an investigator whose investigation ended.
    pub fn over_for_good(&self, agent: &Agent) -> bool {
        if agent.by_person && !agent.unassigned {
            return false;
        }
        if agent.unassigned {
            return true;
        }
        if agent.role == Role::Investigator && agent.issue.is_none() {
            return self
                .investigating(&agent.group)
                .is_none_or(|i| i.agent != agent.id);
        }
        let Some(i) = agent.issue.as_ref().and_then(|id| self.issues.get(id)) else {
            return false;
        };
        if !i.after_merge.is_empty() && i.pulls.keys().all(|p| i.merged.contains(p)) {
            return true;
        }
        if self.before_move(agent) {
            return true;
        }
        if agent.called && i.stage != Stage::Done && !self.needs(i, agent.role) {
            return self.call_over(agent);
        }
        if i.flow.is_some() && !self.agent_is_active_for_stage(agent, i) {
            return true;
        }
        if agent.role == Role::Author {
            let holds = |f: &FolderId| i.folder.as_ref() == Some(f) || i.other_folders.contains(f);
            if (i.folder.is_some() && !agent.held.is_empty() && !agent.held.iter().any(holds))
                || self.replaced(agent)
            {
                return true;
            }
        }
        crate::lifecycle::demand(i, agent.role) == crate::lifecycle::Demand::Finished
    }

    /// The folder `agent` runs in: the work folder it was started in, else, for
    /// a reader, its readers' folder, made on the agent's machine.
    pub fn folder_of(&self, agent: &Agent) -> Option<std::path::PathBuf> {
        if agent.discussion.is_some() {
            return self.agent_folder(agent);
        }
        if let Some(f) = agent.folder.as_ref().and_then(|f| self.folders.get(f)) {
            return Some(std::path::PathBuf::from(f.work_path()));
        }
        match agent.role {
            Role::Author => None,
            Role::Investigator => self
                .groups
                .get(&agent.group)
                .and_then(|g| self.investigator_place(g).1),
            role => agent
                .issue
                .as_ref()
                .and_then(|i| self.issues.get(i))
                .and_then(|i| self.reader_place(i, role).1),
        }
    }

    pub(crate) fn launch_stage(&self, id: &IssueId, role: Role) -> Option<String> {
        let i = self.issues.get(id)?;
        if role == Role::Arbiter
            && let Some(q) = i.open_question()
            && let Some(stage) = self.agents.get(&q.from).and_then(|a| a.stage.clone())
        {
            return Some(stage);
        }
        let mut pass = crate::workflow::Pass::default();
        if role == Role::Arbiter
            && let Some(r) = i.active_reviews().find(|r| {
                r.arbitrating
                    && i.review_request()
                        .is_none_or(|request| request.targets(&r.stage, r.generation, None))
                    && pass
                        .flow(self, id)
                        .is_none_or(|f| f.control.allows(&r.stage))
                    && self.running_for(id, role, Some(&r.stage), None).is_none()
            })
        {
            return Some(r.stage.clone());
        }
        if matches!(role, Role::Author | Role::Refiner)
            && let Some(node) = self.instruction_stage(id, role, None)
        {
            return Some(node.stage.name.clone());
        }
        Some(i.flow.as_ref()?.stage.clone())
    }

    /// What starting an agent takes: its id (`author-3`), the machine and folder
    /// it runs in, and its brief. An author runs in the work folder it holds, a
    /// reader in the readers' folder. `None` when the issue is unknown.
    pub fn launch(
        &self,
        group: &GroupId,
        role: Role,
        issue: &IssueId,
        folder: Option<&FolderId>,
    ) -> Option<Launch> {
        self.launch_for(group, role, issue, folder, None, None, 0)
    }

    /// [`Self::launch`] scoped to an explicit stage, reviewer seat and agent-id offset.
    #[allow(clippy::too_many_arguments)]
    pub fn launch_for(
        &self,
        group: &GroupId,
        role: Role,
        issue: &IssueId,
        folder: Option<&FolderId>,
        stage_override: Option<&str>,
        seat_override: Option<&str>,
        extra_n: u64,
    ) -> Option<Launch> {
        self.build_launch(
            group,
            role,
            issue,
            folder,
            stage_override,
            seat_override,
            extra_n,
            None,
        )
    }

    pub fn launch_discussion(&self, issue: &IssueId, request: u64) -> Result<Launch, String> {
        let i = self.issues.get(issue).ok_or("unknown issue")?;
        let r = i
            .selection
            .start
            .as_ref()
            .filter(|r| r.discussion.is_some() && request == i.selection.requests)
            .ok_or("discussion request expired")?;
        let role = r.role.ok_or("missing discussion role")?;
        let group = self.discussion_group(i, role)?;
        if !self
            .issue_flow(issue)
            .stage_by_name(&r.stage)
            .is_some_and(|s| {
                s.kind == crate::flow::Kind::Session && s.is_worktree() == (role == Role::Author)
            })
        {
            return Err("the named session stage has changed".into());
        }
        self.build_launch(
            &group.id,
            role,
            issue,
            None,
            Some(&r.stage),
            None,
            0,
            r.discussion.as_ref(),
        )
        .ok_or_else(|| "cannot place discussion".into())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_launch(
        &self,
        group: &GroupId,
        role: Role,
        issue: &IssueId,
        folder: Option<&FolderId>,
        stage_override: Option<&str>,
        seat_override: Option<&str>,
        extra_n: u64,
        discussion: Option<&AgentId>,
    ) -> Option<Launch> {
        if role == Role::Investigator {
            return None;
        }
        let i = self.issues.get(issue)?;
        let next = (role == Role::Reviewer && seat_override.is_none())
            .then(|| self.next_unstarted_seat(issue, &[]))
            .flatten();
        let stage_name = stage_override
            .map(str::to_owned)
            .or_else(|| next.as_ref().map(|(stage, _, _)| stage.clone()))
            .or_else(|| self.launch_stage(issue, role));
        let execution = i
            .flow
            .as_ref()
            .and_then(|f| f.execution(stage_name.as_deref()?));
        let seat_name = seat_override
            .map(str::to_owned)
            .or_else(|| next.map(|(_, _, seat)| seat));
        let held = self.agents.values().filter(|a| a.role == role).count() as u64;
        let n = held.max(self.counters.agents.get(&role).copied().unwrap_or(0)) + 1 + extra_n;
        let (machine, path) = match folder.and_then(|f| self.folders.get(f)) {
            Some(f) => (
                f.machine.clone(),
                Some(std::path::PathBuf::from(f.work_path())),
            ),
            None if role == Role::Author && discussion.is_none() => (self.issue_machine(i), None),
            None => self.reader_place(i, role),
        };
        let reads = if folder.is_none() && (role != Role::Author || discussion.is_some()) {
            self.reader_reads(i, role)
        } else {
            crate::placement::ReadersFolder::Empty
        };
        let repos = self.repos_of(i);
        let mut sandbox =
            self.sandbox_at(&Scope::Task(issue.clone()), role, path.as_deref(), &repos);
        let mut held = Vec::new();
        if role == Role::Author && discussion.is_none() {
            for f in folder
                .or(i.folder.as_ref())
                .into_iter()
                .chain(&i.other_folders)
                .filter_map(|id| self.folders.get(id))
            {
                if let Some(sandbox) = &mut sandbox {
                    sandbox.allow_work(f);
                }
                held.push(brief::Held {
                    project: f.project.clone(),
                    repo: self
                        .projects
                        .get(&f.project)
                        .map_or_else(String::new, |p| p.repo.clone()),
                    path: f.work_path().to_string(),
                });
            }
        }
        let chosen = self.chosen_for(
            group,
            role,
            Some(issue),
            stage_name.as_deref(),
            seat_name.as_deref(),
        );
        let mut resumed = None;
        let (mut resume, fresh) = if discussion.is_some() {
            (None, None)
        } else {
            match self.resume_with_prompt(
                issue,
                role,
                &machine,
                folder,
                &chosen,
                stage_name.as_deref(),
                execution,
                seat_name.as_deref(),
                &mut resumed,
            ) {
                Ok(resume) => (Some(resume), None),
                Err(why) => (None, Some(why)),
            }
        };
        let account = match &resume {
            Some(r) => self.agents.get(&r.from).and_then(|a| a.account.clone()),
            None => self.start_account(&Scope::Task(issue.clone()), role, &chosen, &machine),
        };
        let variant = if discussion.is_some() {
            None
        } else {
            self.variant_of(&Scope::Task(issue.clone()), role)
        };
        let mut n = n;
        let agent = discussion.cloned().unwrap_or_else(|| {
            loop {
                let candidate = self.agent_id(role, n);
                if !self.agents.contains_key(&candidate) && !self.checking.contains_key(&candidate)
                {
                    break candidate;
                }
                n += 1;
            }
        });
        let variant_folder = self.variant_folder_of(variant.as_ref(), &agent);
        let passages = variant
            .as_ref()
            .map(crate::variants::Variant::passages)
            .unwrap_or_default();
        let limit = self.prompt_limit(issue);
        let (written, prompt) = if discussion.is_some() {
            brief::discussion(
                role,
                i,
                stage_override?,
                self.source_name(issue),
                path,
                reads,
                limit,
            )
        } else {
            let heard: Vec<_> = self
                .brief_notes_for(issue, role)
                .into_iter()
                .cloned()
                .collect();
            let evidence = self.evidence(i, role, stage_name.as_deref(), &heard);
            let (written, prompt) = brief::stage(
                role,
                &i.for_review(stage_name.as_deref()),
                self.source_name(issue),
                &self.area_repos(issue),
                brief::Workplace {
                    folder: path,
                    shared: false,
                    reads,
                    held,
                    notes: self.brief_notes_for_stage(
                        issue,
                        &repos,
                        role,
                        stage_name.as_deref(),
                        seat_name.as_deref(),
                    ),
                    issue_notes: heard,
                    passages,
                    handover: if role == Role::Author {
                        self.handover_text(issue)
                    } else {
                        None
                    },
                },
                &self.pulled(i),
                &self.rules_for(issue, group),
                (evidence, limit),
            );
            (written, prompt.with_heads(self, i))
        };
        let spans = prompt.spans.clone();
        let prompts = crate::prompt::Modes::new(prompt, resumed, resume.as_ref(), limit);
        if let (Some(resume), Some(rendered)) = (&mut resume, &prompts.resume) {
            resume.message = rendered.text();
        }
        let mut launch = Launch {
            fork: None,
            discussion: discussion.map(|_| i.selection.requests),
            prompts,
            initial: None,
            check: None,
            agent,
            group: group.clone(),
            machine,
            folder: folder.cloned(),
            resume,
            fresh,
            account,
            variant,
            cut: None,
            config_home: None,
            variant_folder,
            stage: stage_name,
            execution: execution.filter(|_| discussion.is_none()),
            seat: seat_name,
            brief: crate::launch::Brief {
                runtime: chosen.runtime,
                model: chosen.model,
                effort: chosen.effort,
                permission: self
                    .setting_text(issue, Some(role), "permission")
                    .unwrap_or_default(),
                compact_at: self.setting_count(issue, Some(role), "compact_at"),
                subagent_model: self.setting_text(issue, Some(role), "subagent_model"),
                sandbox,
                ..written
            },
            spans,
        };
        launch.fork = self.warm_fork(&launch);
        Some(launch)
    }

    /// The session the next agent of `role` on `issue` is to carry on: the role's
    /// last agent's, resumed to hear the messages waiting for the role
    /// ([`Self::call_resume`]), else the one [`Self::resume_of`] takes.
    pub fn start_resume(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
    ) -> Result<crate::launch::Resume, crate::launch::Fresh> {
        self.start_resume_for(issue, role, machine, folder, chosen, None, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn start_resume_for(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
        stage: Option<&str>,
        execution: Option<u32>,
        seat: Option<&str>,
    ) -> Result<crate::launch::Resume, crate::launch::Fresh> {
        self.resume_with_prompt(
            issue, role, machine, folder, chosen, stage, execution, seat, &mut None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resume_with_prompt(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
        stage: Option<&str>,
        execution: Option<u32>,
        seat: Option<&str>,
        prompt: &mut Option<crate::prompt::Prompt>,
    ) -> Result<crate::launch::Resume, crate::launch::Fresh> {
        self.call_resume(issue, role, machine, folder).map_or_else(
            || {
                self.resume_of_for(
                    issue, role, machine, folder, chosen, stage, execution, seat, prompt,
                )
            },
            Ok,
        )
    }

    /// The last session to resume for an interruption, fix or review round,
    /// or why the next agent starts fresh.
    pub fn resume_of(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
    ) -> Result<crate::launch::Resume, crate::launch::Fresh> {
        self.resume_of_for(
            issue, role, machine, folder, chosen, None, None, None, &mut None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn resume_of_for(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
        stage: Option<&str>,
        execution: Option<u32>,
        seat: Option<&str>,
        prompt: &mut Option<crate::prompt::Prompt>,
    ) -> Result<crate::launch::Resume, crate::launch::Fresh> {
        use crate::launch::Fresh;
        let code_review = role == Role::Reviewer
            && self
                .issues
                .get(issue)
                .and_then(|i| i.review_for(Some(stage?)))
                .is_some_and(|r| !r.pre_worktree);
        let mut of_role: Vec<&Agent> = self
            .agents
            .values()
            .filter(|a| {
                a.discussion.is_none()
                    && a.issue.as_ref() == Some(issue)
                    && a.role == role
                    && (stage.is_none() || a.stage.as_deref() == stage)
                    && (seat.is_none() || a.seat.as_deref() == seat)
                    && (code_review || execution.is_none() || a.execution == execution)
            })
            .collect();
        of_role.sort_by_key(|a| a.started);
        let last = of_role
            .into_iter()
            .rev()
            .find(|a| !a.not_started || a.resumed_from.is_some())
            .filter(|a| {
                !code_review
                    || a.execution == execution
                    || self
                        .issues
                        .get(issue)
                        .is_some_and(|i| self.carries_over(a, i))
            })
            .ok_or(Fresh::FirstOfRole)?;
        if last.not_started {
            return Err(Fresh::NotStarted);
        }
        if last.unassigned {
            return Err(Fresh::Unassigned);
        }
        if self.before_move(last) {
            return Err(Fresh::BeforeMove);
        }
        if self.person_stops.contains_key(&last.id) {
            return Err(Fresh::StoppedByPerson);
        }
        if last.stopped_idle {
            return Err(Fresh::StoppedIdle);
        }
        if self.renewed_past(last) {
            return Err(Fresh::Renewed);
        }
        let i = self.issues.get(issue).ok_or(Fresh::NotWaitedOn)?;
        let round = match (i.to_tell(), i.stage) {
            (Some(Role::Author), _) if role == Role::Author => Some(None),
            (Some(Role::Reviewer), Stage::InReview { round }) if role == Role::Reviewer => {
                Some(Some(round))
            }
            _ => None,
        };
        let ended_between = round.is_some() && last.state == AgentState::Ended;
        if !last.lost_waited_on && !ended_between {
            return Err(Fresh::NotWaitedOn);
        }
        if last.moved_from.is_some() && !last.briefed {
            return Err(Fresh::MovedUnbriefed);
        }
        let session_id = last.session_id.clone().ok_or(Fresh::NoSession)?;
        if chosen.runtime.is_some() && chosen.runtime != last.runtime {
            return Err(Fresh::RuntimeChanged);
        }
        if chosen.model != last.model {
            return Err(Fresh::ModelChanged);
        }
        if &last.machine != machine {
            return Err(Fresh::MachineChanged);
        }
        if last.folder.as_ref() != folder {
            return Err(Fresh::FolderChanged);
        }
        let scope = Scope::Task(issue.clone());
        if !Self::same_variant(
            last.variant.as_ref(),
            self.variant_of(&scope, role).as_ref(),
        ) {
            return Err(Fresh::OtherVariant);
        }
        if last.resumed_from.is_some() {
            let started = self
                .activity
                .started_ms(&last.id)
                .ok_or(Fresh::UnknownDuration)?;
            let ended = self
                .activity
                .since_ms(&last.id)
                .ok_or(Fresh::UnknownDuration)?;
            if ended.saturating_sub(started) < RESUME_LOST_WITHIN_MS {
                return Err(Fresh::LostSoonAfterResume);
            }
        }
        let message = match round {
            Some(n) if !i.told => {
                let rendered = self.continuation(last, i, n, &i.fix);
                let text = rendered.text();
                *prompt = Some(rendered);
                text
            }
            _ if last.lost_waited_on => brief::resume_message(role, issue, &last.id),
            _ => brief::resume_after_end(role, issue, &last.id),
        };
        let message = match self.handover_text(issue).filter(|_| last.lost_waited_on) {
            Some(handover) => format!("{message}\n\n{handover}"),
            None => message,
        };
        Ok(crate::launch::Resume {
            by_person: false,
            from: last.id.clone(),
            session_id,
            message,
            messages: Vec::new(),
        })
    }

    /// The text of every kept rule, in the order they were proposed.
    pub fn kept_rules(&self) -> Vec<String> {
        self.rules
            .values()
            .filter(|r| r.state == RuleState::Kept)
            .map(|r| r.text.clone())
            .collect()
    }

    /// Stops the running agents of `roles` on `issue`.
    pub(crate) fn stop(&self, issue: &IssueId, roles: &[Role]) -> Vec<Effect> {
        self.agents
            .values()
            .filter(|a| {
                a.issue.as_ref() == Some(issue)
                    && roles.contains(&a.role)
                    && !a.by_person
                    && a.state != AgentState::Ended
            })
            .map(|a| Effect::StopAgent {
                agent: a.id.clone(),
            })
            .collect()
    }

    /// Enters the reviews of the submitted work once the session check passes.
    pub(crate) fn enter_ready(
        i: &mut Issue,
        issue: &IssueId,
        flow_def: &crate::flow::Flow,
        reviewed: bool,
        tests: &Option<crate::tests_changed::ReadyTests>,
        out: &mut Vec<Effect>,
    ) {
        if matches!(i.stage, Stage::Working | Stage::Fixing { .. }) {
            if flow_def.blocked_after_author(i).is_some() {
                if let Some(author) = flow_def.stage_of(Step::Author) {
                    i.flow
                        .get_or_insert_default()
                        .completed
                        .insert(author.name.clone());
                }
                i.defer(crate::selection::Deferred::Submit {
                    phase: i.stage,
                    tests: tests.clone(),
                });
                return;
            }
            let mut round = i.next_round();
            if let Some(author) = flow_def.stage_of(Step::Author)
                && !i.review_waived
                && (i.flow.is_some() || flow_def.has_parallel_stages() || flow_def.has_commands())
            {
                let flow = i.flow.get_or_insert_with(Default::default);
                flow_def.complete_submission(flow, author);
                flow_def.activate_reviews(flow, true);
                if let Some(r) = &flow.review {
                    flow.stage.clone_from(&r.stage);
                    round = r.round;
                } else {
                    i.review_waived = reviewed
                        && flow.command.is_none()
                        && flow_def
                            .merge_stage()
                            .is_none_or(|s| s.after.iter().all(|p| flow.completed.contains(p)));
                }
            }
            i.stage = Stage::InReview { round };
            i.round = round;
            i.review_ok = i.pending_command().is_none()
                && (i.review_waived || !reviewed && i.active_review().is_none());
            if let Some(flow) = &i.flow
                && let Some(merge) = flow_def.merge_stage()
                && !merge.after.iter().all(|s| flow.completed.contains(s))
                && !i.review_waived
            {
                i.review_ok = false;
            }
            i.forget_checks();
            i.fix.clear();
            i.told = false;
            i.fix_keeps_round = false;
            i.revised_from.clear();
            if !i.review_waived {
                i.tests = Some(TestReport {
                    round,
                    size: tests
                        .as_ref()
                        .map(|t| t.size.clone())
                        .filter(|s| !s.is_empty()),
                    started_ms: None,
                    changes: tests.as_ref().map(|t| t.changes.clone()),
                    base: tests
                        .as_ref()
                        .map(|t| t.base.clone())
                        .filter(|c| !c.is_empty()),
                    head: tests
                        .as_ref()
                        .map(|t| t.head.clone())
                        .filter(|c| !c.is_empty()),
                    bug: None,
                });
                i.set_checks(CheckState::Running);
                if i.plan.as_ref().is_some_and(|p| p.bug_test.is_some()) {
                    out.push(Effect::RunBugTest {
                        issue: issue.clone(),
                        round,
                    });
                }
            }
        }
    }

    /// Sends an issue back to its author with what to fix, and stops its running
    /// arbiters (`arbiters`, from [`Self::stop`]).
    pub(crate) fn send_back(
        i: &mut Issue,
        round: u8,
        points: Vec<String>,
        keeps_round: bool,
        arbiters: Vec<Effect>,
        out: &mut Vec<Effect>,
    ) {
        out.extend(arbiters);
        i.checks_wait();
        if i.stage == Stage::Merging {
            i.selection.release_merge();
        }
        i.stage = Stage::Fixing { round };
        i.fix.clone_from(&points);
        i.told = false;
        i.revised_from.clear();
        i.fix_keeps_round = keeps_round;
        out.push(Effect::RequestFix {
            issue: i.id.clone(),
            points,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_seat_review(
        &mut self,
        issue_id: &IssueId,
        stage: &str,
        generation: u32,
        round: u8,
        seat: &str,
        agent: Option<&AgentId>,
        verdict: &Verdict,
        failed: &[usize],
        open: &[usize],
        dispute: bool,
        report: Option<&crate::event::ReviewReport>,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let one_round = self.one_round();
        let flow_def = pass.definition(self, issue_id);
        let ran_as = agent.and_then(|r| self.ran_as(r));
        let arbiter_running = self
            .running_for(issue_id, Role::Arbiter, Some(stage), None)
            .is_some();
        let in_session = self.issues.get(issue_id).is_some_and(Issue::in_session);
        let mut passed = false;
        let mut rewind_args: Option<(String, u8, Vec<String>)> = None;
        let heads = self.issues.get(issue_id).map(Issue::pull_heads);
        if let Some(i) = self.issues.get_mut(issue_id)
            && i.accepts_reviews()
            && !i.review_ok
            && let Some(flow) = i.flow.as_mut()
            && let Some(rev) = flow.review_mut(stage)
            && ((!in_session && !i.preparation.pending()) || rev.pre_worktree)
            && rev.generation == generation
            && rev.round == round
            && !rev.arbitrating
            && rev.seats.iter().any(|s| s == seat)
            && !rev.seat_done(seat)
        {
            let pre_worktree = rev.pre_worktree;
            let points = match verdict {
                Verdict::Approve => Vec::new(),
                Verdict::Block { points } => points.clone(),
            };
            let blocks = match verdict {
                Verdict::Approve => false,
                Verdict::Block { points } if pre_worktree => !points.is_empty(),
                Verdict::Block { .. } => !one_round || !failed.is_empty(),
            };
            rev.seat_state.entry(seat.to_string()).or_default().verdict =
                Some(crate::model::SeatVerdict {
                    agent: agent.cloned(),
                    approve: !blocks,
                    points: points.clone(),
                    failed: failed.to_vec(),
                    open: open.to_vec(),
                    dispute,
                });
            if !rev.all_verdicts_in() {
                return;
            }
            let block_points = rev.aggregated_points();
            let single = rev.seats.len() == 1;
            let record_points = if single { points } else { block_points.clone() };
            let record = Review {
                size: report.and_then(|r| r.size.clone()),
                opened: report.and_then(|r| r.opened.clone()),
                took_ms: report.and_then(|r| r.took_ms),
                round,
                reviewer: agent.filter(|_| single).cloned(),
                approve: block_points.is_empty(),
                states: vec![PointState::Open; record_points.len()],
                points: record_points,
                replies: Vec::new(),
                outcome: None,
                ran_as: ran_as.filter(|_| single),
                tests: i.tests.clone().filter(|t| t.round == round),
                heads: heads.unwrap_or_default(),
            };
            let disputed = rev.seats.iter().any(|s| {
                rev.seat_state
                    .get(s)
                    .and_then(|st| st.verdict.as_ref())
                    .is_some_and(|v| v.dispute)
            });
            let verdicts = rev.seat_state.values().filter_map(|s| s.verdict.as_ref());
            let failures: Vec<_> = verdicts
                .clone()
                .flat_map(|v| v.failed.iter().copied())
                .collect();
            let kept: Vec<_> = verdicts.flat_map(|v| v.open.iter().copied()).collect();
            if block_points.is_empty() {
                passed = true;
            } else {
                rev.block_points = block_points.clone();
                let cap = flow_def
                    .stage_by_name(stage)
                    .map_or(1, crate::flow::Stage::review_rounds);
                if disputed || round >= cap {
                    if let Some(group) = i.group.clone() {
                        rev.arbitrating = true;
                        if !in_session {
                            i.stage = Stage::Arbitration { round };
                        }
                        if !arbiter_running {
                            out.push(Effect::StartAgent {
                                group,
                                role: Role::Arbiter,
                                issue: issue_id.clone(),
                                folder: None,
                            });
                        }
                    }
                } else {
                    rewind_args = Some((stage.to_string(), round, block_points));
                }
                flow.review_budgets.insert(stage.to_string(), round);
            }
            if !pre_worktree {
                Self::judge(i, Some(stage), round, Some(&failures), Some(&kept));
            }
            if let Some(flow) = &mut i.flow {
                flow.last_review.insert(stage.to_string(), i.reviews.len());
            }
            i.reviews.push(record);
        }
        if passed {
            self.advance_stage(issue_id, stage, out, flow_def);
        }
        if let Some((stage_name, round, points)) = rewind_args {
            self.rewind_to_target(issue_id, &stage_name, round, points, false, out, pass);
        }
    }

    fn offer_reviews(i: &Issue, round: u8, def: Option<&crate::flow::Flow>, out: &mut Vec<Effect>) {
        if i.active_review().is_none() {
            out.push(Effect::StartReview {
                issue: i.id.clone(),
                round,
            });
            return;
        }
        for rev in i
            .active_reviews()
            .filter(|r| !r.arbitrating && def.is_none_or(|f| f.control.allows(&r.stage)))
        {
            for seat in &rev.seats {
                if rev.seat_done(seat) || rev.seat_told(seat) {
                    continue;
                }
                if (rev.seats.len() > 1 || i.flow.as_ref().is_some_and(|f| !f.siblings.is_empty()))
                    && let Some(group) = &i.group
                {
                    out.push(Effect::StartAgent {
                        group: group.clone(),
                        role: Role::Reviewer,
                        issue: i.id.clone(),
                        folder: None,
                    });
                } else {
                    out.push(Effect::StartReview {
                        issue: i.id.clone(),
                        round: rev.round,
                    });
                }
            }
        }
    }

    /// Whether a code reviewer of `issue` hears its change now: the review is
    /// open ([`Issue::code_review_open`]) and waits on no bug test.
    pub fn review_open(&self, issue: &IssueId) -> bool {
        self.issues
            .get(issue)
            .is_some_and(|i| i.code_review_open() && self.bug_test_due(i).is_none())
    }

    /// Whether the code review of `i` is to be offered: it is open, unapproved
    /// and not told, no command runs before it and no person asked for it.
    pub(crate) fn review_due(&self, i: &Issue) -> bool {
        matches!(i.stage, Stage::InReview { .. })
            && !i.review_ok
            && !i.told
            && i.review_request().is_none()
            && !i.in_pre_worktree_review()
            && (i.pending_command().is_none() || i.active_review().is_some())
            && self.review_open(&i.id)
    }

    fn offer_due_review(
        &self,
        issue: &IssueId,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        if let Some(i) = self.issues.get(issue).filter(|i| self.review_due(i))
            && let Stage::InReview { round } = i.stage
            && !out.iter().any(|e| {
                matches!(
                    e,
                    Effect::StartReview { .. }
                        | Effect::StartAgent {
                            role: Role::Reviewer,
                            ..
                        }
                )
            })
        {
            Self::offer_reviews(i, round, pass.flow(self, issue), out);
        }
    }

    pub(crate) fn stop_reviews(
        &self,
        id: &IssueId,
        affected: impl Fn(&str) -> bool,
    ) -> Vec<Effect> {
        self.agents
            .values()
            .filter(|a| {
                a.works_on(id)
                    && !a.by_person
                    && matches!(a.role, Role::Reviewer | Role::Arbiter)
                    && a.stage.as_deref().is_some_and(&affected)
                    && self.agent_is_active_for_stage(a, &self.issues[id])
            })
            .map(|a| Effect::StopAgent {
                agent: a.id.clone(),
            })
            .collect()
    }

    pub(crate) fn advance_stage(
        &mut self,
        id: &IssueId,
        stage: &str,
        out: &mut Vec<Effect>,
        def: &crate::flow::Flow,
    ) {
        let person = self.person_merges(id);
        out.extend(self.stop_reviews(id, |name| name == stage));
        let Some(i) = self.issues.get_mut(id) else {
            return;
        };
        let alongside_session = i.in_session() && i.review_for(Some(stage)).is_some();
        let fixing = i.fixing_in_review();
        let open = i.code_review_open();
        let Some(flow) = i.flow.as_mut() else { return };
        flow.completed.insert(stage.to_owned());
        if fixing
            && def
                .stage_by_name(stage)
                .is_some_and(|s| s.kind == crate::flow::Kind::Run)
        {
            return;
        }
        flow.retain_reviews(|r| r.stage != stage);
        flow.review_budgets.remove(stage);
        let previous = flow.generation;
        def.activate_reviews(flow, true);
        let finding = i.plan.as_ref().is_some_and(|p| p.finding().is_some());
        if finding {
            def.skip_branch(flow);
            i.review_ok = def.finding_approved(flow);
        }
        if !alongside_session
            && flow.review.is_none()
            && flow.command.is_none()
            && def
                .due_after(&flow.completed)
                .any(|s| !def.control.allows(&s.name))
            && !def
                .due_after(&flow.completed)
                .any(|s| def.control.allows(&s.name))
        {
            i.defer(crate::selection::Deferred::Advance {
                last: stage.to_owned(),
                phase: i.stage,
            });
            return;
        }
        if let Some(group) = &i.group {
            for rev in flow
                .reviews()
                .filter(|r| r.generation > previous && (r.pre_worktree || open))
            {
                out.extend(rev.seats.iter().map(|_| Effect::StartAgent {
                    group: group.clone(),
                    role: Role::Reviewer,
                    issue: id.clone(),
                    folder: None,
                }));
            }
        }
        if flow.command.is_some() {
            i.review_ok = false;
            return;
        }
        if alongside_session {
            return;
        }
        flow.revised_by = None;
        i.fix.clear();
        i.told = false;
        if let Some(next) = def.stages.iter().find(|s| {
            s.kind == crate::flow::Kind::Session
                && def.control.allows(&s.name)
                && !flow.completed.contains(&s.name)
                && s.after.iter().all(|p| flow.completed.contains(p))
        }) {
            flow.enter(&next.name);
            i.review_ok = false;
            i.stage = if next.is_worktree() {
                Stage::Ready
            } else {
                Stage::Refining
            };
            return;
        }
        if flow.review.is_some() {
            i.focus_review();
            return;
        }
        if let Some(merge) = def.merge_stage() {
            if !merge.after.iter().all(|p| flow.completed.contains(p)) {
                return;
            }
            if finding {
                flow.waived_reviews.clear();
                i.stage = Stage::Merging;
                if i.review_ok {
                    i.settle_blocks(Outcome::BorneOut);
                }
                return;
            }
            if !flow.skipped.is_empty()
                && def.ancestors(&merge.name).into_iter().any(|name| {
                    flow.skipped_current(name)
                        && def
                            .stage_by_name(name)
                            .is_some_and(|s| s.kind == crate::flow::Kind::Review)
                })
            {
                i.review_ok = false;
                i.stage = Stage::Merging;
                return;
            }
        }
        i.settle_blocks(Outcome::BorneOut);
        i.review_ok = true;
        Self::try_merge(i, person, out);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rewind_to_target(
        &mut self,
        issue_id: &IssueId,
        from_review_stage: &str,
        review_round: u8,
        points: Vec<String>,
        waive_review_stage: bool,
        out: &mut Vec<Effect>,
        pass: &mut crate::workflow::Pass,
    ) {
        let previous = pass.definition(self, issue_id);
        let Some(prior) = previous.revise_target(from_review_stage) else {
            return;
        };
        if !previous.control.allows(&prior.name) {
            let mut downstream = previous.descendants(&prior.name);
            let issue = &self.issues[issue_id];
            if issue
                .review_request()
                .is_some_and(|r| r.stage == from_review_stage)
                && issue.selection.failed_check.is_some()
            {
                for sibling in issue
                    .active_reviews()
                    .filter(|r| r.arbitrating && r.stage != from_review_stage)
                {
                    downstream.remove(sibling.stage.as_str());
                }
            }
            out.extend(self.stop_reviews(issue_id, |name| {
                downstream.contains(name) || name == prior.name
            }));
            let i = self.issues.get_mut(issue_id).expect("revising issue");
            if let Some(flow) = &mut i.flow {
                flow.retain_reviews(|r| {
                    r.stage != prior.name && !downstream.contains(r.stage.as_str())
                });
                flow.completed
                    .retain(|s| s != &prior.name && !downstream.contains(s.as_str()));
            }
            i.review_ok = false;
            i.fix = points;
            i.told = false;
            i.defer(crate::selection::Deferred::Revise {
                from: from_review_stage.to_owned(),
                round: review_round,
                waive: waive_review_stage,
            });
            return;
        }
        let previous_author = self.issues[issue_id]
            .selection
            .get(&prior.name)
            .filter(|s| s.stage.is_worktree())
            .cloned();
        let revised_by = self.issues[issue_id]
            .selection
            .get(from_review_stage)
            .map_or_else(|| from_review_stage.to_owned(), |s| s.current.clone());
        let selected = self.issues[issue_id].selection.stages.len();
        let Some(name) = self.reopen_target(issue_id, previous, &prior.name, out) else {
            return;
        };
        if self.issues[issue_id].selection.stages.len() != selected {
            pass.reopened(issue_id);
        }
        let flow_def = pass.definition(self, issue_id);
        let Some(target) = flow_def.stage_by_name(&name).cloned() else {
            return;
        };
        let from_review_stage = revised_by.as_str();
        self.record_step_rewind(issue_id, &target.name);
        let descendants = flow_def.descendants(&target.name);
        let person = self.person_merges(issue_id);
        let target_pre = flow_def.is_pre_worktree(&target.name);
        let group = self.issues.get(issue_id).and_then(|i| i.group.clone());
        out.extend(self.stop_reviews(issue_id, |s| s == target.name || descendants.contains(s)));
        if target_pre {
            if let Some(i) = self.issues.get_mut(issue_id) {
                i.heads.clear();
                i.tidy.reopen();
                i.branches.clear();
                i.fork_pulls.clear();
                i.pulls.clear();
            }
            out.extend(self.stop(issue_id, &[Role::Author]));
            let folders = self
                .issues
                .get_mut(issue_id)
                .map_or_else(Vec::new, Issue::take_folders);
            self.release(folders, out);
        }
        let author = target.kind == crate::flow::Kind::Session && !target_pre;
        let step = author
            .then(|| {
                self.failed_again(
                    issue_id,
                    review_round,
                    if waive_review_stage {
                        "arbiter ruling"
                    } else {
                        "review block"
                    },
                    waive_review_stage,
                )
            })
            .flatten();
        let changed_author = previous_author.is_some_and(|old| {
            old.stage != target
                || old.inputs.iter().any(|(repo, input)| {
                    let (_, agents, _) = self.issue_instructions(issue_id, repo);
                    input
                        .agents
                        .iter()
                        .any(|(role, text)| agents.get(role) != Some(text))
                })
        });
        let renewed = self
            .running(issue_id, Role::Author)
            .filter(|a| changed_author || self.renewed_past(a))
            .map(|a| a.id.clone());
        let Some(i) = self.issues.get_mut(issue_id) else {
            return;
        };
        i.settle_approvals(Outcome::SentBack);
        let Some(flow) = i.flow.as_mut() else { return };
        flow.retain_reviews(|r| r.stage != target.name && !descendants.contains(r.stage.as_str()));
        if flow
            .command
            .as_ref()
            .is_some_and(|c| c.step.is_none() && descendants.contains(c.stage.as_str()))
        {
            flow.command = None;
        }
        if target.kind != crate::flow::Kind::Review {
            flow.enter(&target.name);
        }
        for name in descendants.into_iter().chain([target.name.as_str()]) {
            flow.completed.remove(name);
            flow.stage_results.remove(name);
            flow.waived_reviews.remove(name);
            if name != from_review_stage {
                flow.review_budgets.remove(name);
                flow.last_review.remove(name);
            }
        }
        if waive_review_stage {
            flow.waived_reviews.insert(from_review_stage.to_string());
            flow.review_budgets.remove(from_review_stage);
        } else {
            flow.waived_reviews.remove(from_review_stage);
        }
        flow.revised_by = Some(from_review_stage.to_string());

        match target.kind {
            crate::flow::Kind::Session if target_pre => {
                i.stage = Stage::Refining;
                i.review_ok = false;
                i.review_waived = false;
                i.forget_checks();
                i.tests = None;
                i.revised_from.clear();
                i.fix.clone_from(&points);
                i.told = false;
                if let Some(group) = group {
                    out.push(Effect::StartAgent {
                        group,
                        role: Role::Refiner,
                        issue: issue_id.clone(),
                        folder: None,
                    });
                }
            }
            crate::flow::Kind::Session => {
                i.review_ok = false;
                i.review_waived = false;
                Self::send_back(i, review_round, points, waive_review_stage, Vec::new(), out);
                Self::step_up(i, step, out);
                if let Some(agent) = renewed {
                    Self::stop_instead_of_fix(issue_id, agent, out);
                }
            }
            crate::flow::Kind::Review => {
                let source_note = flow_def.source_note(flow, &target.name);
                let rev_round = 1;
                flow.review_budgets.remove(&target.name);
                flow.enter_review(&target, target_pre, source_note, rev_round, true);
                flow.stage.clone_from(&target.name);
                i.stage = Stage::InReview { round: rev_round };
                i.round = rev_round;
                i.review_ok = false;
                i.review_waived = false;
                if target_pre {
                    i.forget_checks();
                    i.tests = None;
                }
                i.revised_from.clear();
                i.told = false;
                i.fix = points;
                if (target_pre || i.code_review_open())
                    && let Some(group) = group
                {
                    for _ in &target.reviewers {
                        out.push(Effect::StartAgent {
                            group: group.clone(),
                            role: Role::Reviewer,
                            issue: issue_id.clone(),
                            folder: None,
                        });
                    }
                }
            }
            crate::flow::Kind::Run => {
                flow.passed_commands.remove(&target.name);
                flow_def.queue_command(flow, &target);
                i.review_ok = false;
                i.stage = if target_pre {
                    Stage::Refining
                } else {
                    Stage::InReview {
                        round: review_round,
                    }
                };
            }
            crate::flow::Kind::Merge => {
                i.review_ok = true;
                Self::try_merge(i, person, out);
            }
        }
    }

    pub(crate) fn check_failed(
        &mut self,
        issue: &IssueId,
        points: Vec<String>,
        reason: &str,
        out: &mut Vec<Effect>,
    ) {
        let arbiters = self.stop(issue, &[Role::Arbiter]);
        let round = self.issues[issue].round;
        let step = self.failed_again(issue, round, reason, false);
        let i = self.issues.get_mut(issue).expect("checked issue");
        i.tells_from = self.applied;
        if matches!(i.stage, Stage::InReview { .. }) && !i.revised_from.is_empty() {
            i.fix.clone_from(&points);
            i.told = false;
            out.push(Effect::RequestFix {
                issue: issue.clone(),
                points,
            });
        } else {
            i.review_ok = false;
            i.settle_approvals(Outcome::SentBack);
            Self::send_back(i, round, points, true, arbiters, out);
        }
        Self::step_up(i, step, out);
    }

    /// What a person's overturn of an arbiter's ruling does to its issue, and
    /// whether it sent the issue back to its author. Once the issue has merged
    /// nothing changes: the loop cannot undo a merge.
    fn overturn_ruling(
        i: &mut Issue,
        was_approve: bool,
        person: bool,
        reason: &str,
        reviewers: Vec<Effect>,
        arbiters: Vec<Effect>,
        out: &mut Vec<Effect>,
    ) -> bool {
        if was_approve {
            match i.stage {
                Stage::Arbitration { round } | Stage::InReview { round } => {
                    if matches!(i.stage, Stage::InReview { .. }) {
                        out.extend(reviewers);
                    }
                    i.review_ok = false;
                    Self::send_back(i, round, vec![reason.to_string()], false, arbiters, out);
                    return true;
                }
                Stage::Merging => {
                    i.review_ok = false;
                    let round = i.round.max(1);
                    Self::send_back(i, round, vec![reason.to_string()], false, arbiters, out);
                    return true;
                }
                Stage::Fixing { .. } => {
                    i.fix.push(reason.to_string());
                    i.told = false;
                    out.push(Effect::RequestFix {
                        issue: i.id.clone(),
                        points: i.fix.clone(),
                    });
                }
                _ => {}
            }
        } else {
            match i.stage {
                Stage::Fixing { .. } => i.review_waived = true,
                Stage::InReview { .. } => {
                    out.extend(reviewers);
                    i.review_waived = true;
                    i.review_ok = true;
                    i.checks_wait();
                    Self::try_merge(i, person, out);
                }
                _ => {}
            }
        }
        false
    }

    /// The step up the escalation ladder ([`World::escalation`]) a send-back the
    /// change earned leads to, with the author running now. None when no step is
    /// due.
    pub(crate) fn failed_again(
        &self,
        issue: &IssueId,
        round: u8,
        reason: &str,
        judged: bool,
    ) -> Option<(Escalation, Option<AgentId>)> {
        let step = self.escalation(issue, round, reason, judged)?;
        let author = self.running(issue, Role::Author).map(|a| a.id.clone());
        Some((step, author))
    }

    /// Counts a send-back the change earned, after [`Self::send_back`], and takes
    /// the step up the ladder that was due ([`Self::failed_again`]). A running
    /// author is stopped instead of told the fix.
    pub(crate) fn step_up(
        i: &mut Issue,
        step: Option<(Escalation, Option<AgentId>)>,
        out: &mut [Effect],
    ) {
        i.send_backs = i.send_backs.saturating_add(1);
        let Some((step, author)) = step else {
            return;
        };
        i.escalations.push(step);
        if let Some(agent) = author {
            Self::stop_instead_of_fix(&i.id, agent, out);
        }
    }

    /// Stops `agent`, a running author a fresh one replaces, in place of the
    /// fix just asked of it: the fresh author hears the fix in its brief. One
    /// already stopped by the same send-back is left as it is.
    fn stop_instead_of_fix(issue: &IssueId, agent: AgentId, out: &mut [Effect]) {
        let told = out
            .iter()
            .rposition(|e| matches!(e, Effect::RequestFix { issue: i, .. } if i == issue));
        if let Some(n) = told {
            out[n] = Effect::StopAgent { agent };
        }
    }

    /// Marks each of the plan's checks failed when `failed` names it and passed
    /// otherwise, and each point of the round before open when `open` names it and
    /// resolved otherwise, from a reviewer's verdict on round `round` of `i`.
    fn judge(
        i: &mut Issue,
        stage: Option<&str>,
        round: u8,
        failed: Option<&[usize]>,
        open: Option<&[usize]>,
    ) {
        if let Some(failed) = failed {
            for (n, c) in (1..).zip(i.plan.iter_mut().flat_map(|p| p.checks.iter_mut())) {
                c.state = Some(if failed.contains(&n) {
                    CheckState::Failed
                } else {
                    CheckState::Passed
                });
            }
        }
        if let Some(open) = open
            && let Some(index) = i.previous_review_for(stage, round)
            && let Some(before) = i.reviews.get_mut(index)
        {
            before.states = (1..=before.points.len())
                .map(|n| {
                    if open.contains(&n) {
                        PointState::Open
                    } else {
                        PointState::Resolved
                    }
                })
                .collect();
        }
    }

    /// Merges when the review and the checks have both passed, unless a person
    /// merges the issue (`person`): then it only waits in merging.
    pub(crate) fn try_merge(issue: &mut Issue, person: bool, out: &mut Vec<Effect>) {
        if issue.review_ok && issue.checks_ok == Some(true) && issue.pending_command().is_none() {
            if let Some(flow) = &mut issue.flow {
                flow.waived_reviews.clear();
            }
            issue.stage = Stage::Merging;
            if !person {
                out.push(Effect::Merge {
                    issue: issue.id.clone(),
                });
            }
        }
    }

    /// Records that a commit pushed to `repo`'s pull request while `i` is in
    /// review moved its head on from `before`, at `at` events applied. The round
    /// stays and its reviewer is told of the new head ([`Issue::revised_from`]).
    fn revised(i: &mut Issue, repo: &ProjectId, before: &str, at: u64) {
        if i.told || !i.revised_from.is_empty() {
            i.revised_from
                .entry(repo.clone())
                .or_insert_with(|| before.to_string());
        }
        i.forget_checks();
        if let Some(report) = &mut i.tests {
            report.size = None;
        }
        i.told = false;
        i.tells_from = at;
        for rev in i
            .flow
            .iter_mut()
            .flat_map(crate::model::FlowState::reviews_mut)
            .filter(|rev| !rev.pre_worktree)
        {
            rev.seat_state.clear();
            rev.block_points.clear();
            rev.arbitrating = false;
        }
        i.fix.clear();
        if !i.review_waived {
            i.review_ok = false;
        }
    }

    /// Whether a person merges `issue`'s pull requests, by `merged_by`, and the
    /// daemon does not.
    pub fn person_merges(&self, issue: &IssueId) -> bool {
        self.setting_text(issue, None, "merged_by").as_deref() == Some("person")
    }

    /// Owes a switch back to its default branch to each main folder among
    /// `folders` that was prepared for `issue`, which has finished with them.
    /// Call it before [`Self::release`], which forgets what a folder was prepared for.
    fn owe_switch_backs(&mut self, issue: &IssueId, folders: &[FolderId]) {
        for id in folders {
            if let Some(f) = self.folders.get_mut(id)
                && f.kind == FolderKind::Main
                && f.prepared.as_ref() == Some(issue)
            {
                f.switch_back = Some(issue.clone());
            }
        }
    }

    /// Frees work folders for the next issue.
    pub(crate) fn release(&mut self, folders: Vec<FolderId>, out: &mut Vec<Effect>) {
        for id in folders {
            if let Some(f) = self.folders.get_mut(&id) {
                f.holder = None;
                f.prepared = None;
                f.prepared_commit = None;
                out.push(Effect::ReleaseFolder { folder: id });
            }
        }
    }

    /// The order a group takes issues in: its milestones first to last, then the
    /// order a person kept ([`World::kept_place`]), then the tracker's order, then the key.
    pub(crate) fn rank(&self, group: &Group, issue: &Issue) -> (usize, usize, u64, String) {
        let milestone = issue
            .milestone
            .as_ref()
            .and_then(|m| group.milestones.iter().position(|g| g == m))
            .unwrap_or(usize::MAX);
        (
            milestone,
            self.kept_place(issue),
            issue.order,
            issue.id.key.clone(),
        )
    }

    /// The issue's place in the order a person kept: its position in the newest `order` list of
    /// `issues/…` that names its number; none named leaves it after every one that is.
    pub(crate) fn kept_place(&self, issue: &Issue) -> usize {
        self.order_lists
            .iter()
            .filter(|((project, _), _)| *project == issue.id.project)
            .filter_map(|(_, (version, list))| {
                list.iter()
                    .position(|n| *n == issue.id.key)
                    .map(|at| (*version, at))
            })
            .max_by_key(|(version, _)| *version)
            .map_or(usize::MAX, |(_, at)| at)
    }

    /// Whether `issue` has left the scope of the group that took it: the group no
    /// longer lists its milestone, its project or its area. A done issue, or one of
    /// a project the configuration no longer lists, has not left.
    pub fn out_of_scope(&self, issue: &Issue) -> bool {
        issue.stage != Stage::Done
            && !self.project_leaving(issue)
            && issue
                .group
                .as_ref()
                .and_then(|g| self.groups.get(g))
                .is_some_and(|g| !self.in_scope(g, issue))
    }

    /// Whether nothing new starts on `issue` because it left its group's scope,
    /// or the daemon is held ([`World::held`]), before any of its pull requests
    /// merged.
    pub fn paused(&self, issue: &Issue) -> bool {
        (issue.publication.comparing
            || self.held
            || self.out_of_scope(issue)
            || self.milestone_blocks(issue))
            && issue.merged.is_empty()
            && issue.stage != Stage::Done
    }

    /// Whether the run of the issue's milestone keeps it from going on: the milestone is paused or
    /// stopped, or runs to a stage the issue is past ([`crate::milestone_run::MilestoneRun`]).
    pub fn milestone_blocks(&self, issue: &Issue) -> bool {
        issue.milestone.as_ref().is_some_and(|m| {
            self.milestone_runs
                .get(&(issue.id.project.clone(), m.clone()))
                .is_some_and(|run| run.blocks(issue.stage))
        })
    }

    /// The actions set for a time that this daemon fires at `now_ms`: those whose time has come,
    /// on a project whose stream it writes, as the events that do them.
    pub fn milestone_actions_due(&self, now_ms: u64) -> Vec<Event> {
        let mut due = Vec::new();
        for ((project, milestone), run) in &self.milestone_runs {
            if !self.writes(&Stream::Project(project.clone())) {
                continue;
            }
            for (action, p) in run.pending.iter().filter(|(_, p)| p.at_ms <= now_ms) {
                due.push(Event::MilestoneActionDue {
                    project: project.clone(),
                    milestone: milestone.clone(),
                    action: *action,
                    until: p.until,
                    until_stage: p.until_stage.clone(),
                });
            }
        }
        due
    }

    /// The earliest time after `now_ms` an action set for a time is due on a project this daemon
    /// writes; none while nothing is pending.
    pub fn milestone_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.milestone_runs
            .iter()
            .filter(|((project, _), _)| self.writes(&Stream::Project(project.clone())))
            .flat_map(|(_, run)| run.pending.values().map(|p| p.at_ms))
            .filter(|at| *at > now_ms)
            .min()
    }

    /// Whether `effect` starts or tells an agent, or asks for a merge, on a paused
    /// issue. The loop drops it; [`World::missing`] asks again once the issue is
    /// back in scope and the daemon is not held.
    pub(crate) fn waits_for_scope(&self, effect: &Effect) -> bool {
        match effect {
            Effect::StartAgent { issue, .. }
            | Effect::RequestFix { issue, .. }
            | Effect::StartReview { issue, .. }
            | Effect::RunStage { issue, .. }
            | Effect::RunBugTest { issue, .. }
            | Effect::PrepareReview { issue, .. }
            | Effect::RunMergeCheck { issue, .. }
            | Effect::Merge { issue } => self.issues.get(issue).is_some_and(|i| self.paused(i)),
            _ => false,
        }
    }

    /// Follows the issues whose group no longer covers them: a refining one whose
    /// refiner has stopped goes back to new, and a ready one another group covers
    /// goes to that group.
    fn follow_scope(&mut self) {
        let mut back = Vec::new();
        let mut moved = Vec::new();
        for i in self.issues.values().filter(|i| self.out_of_scope(i)) {
            match i.stage {
                Stage::Refining
                    if self.running(&i.id, Role::Refiner).is_none()
                        && !self.stopping(&i.id, Role::Refiner) =>
                {
                    back.push(i.id.clone());
                }
                Stage::Ready => {
                    if let Some(group) = self.covering_group(i) {
                        moved.push((i.id.clone(), group));
                    }
                }
                _ => {}
            }
        }
        for id in back {
            if let Some(i) = self.issues.get_mut(&id) {
                i.stage = Stage::New;
                i.group = None;
            }
        }
        for (id, group) in moved {
            if let Some(i) = self.issues.get_mut(&id) {
                i.group = Some(group);
            }
        }
    }

    fn covering_group(&self, issue: &Issue) -> Option<GroupId> {
        self.groups
            .values()
            .find(|g| self.takes(g, issue))
            .map(|g| g.id.clone())
    }

    /// Whether a group works on an issue: one of its projects, and one of its
    /// milestones when it names any. An issue of a project the configuration no
    /// longer lists is in no group's scope.
    pub(crate) fn in_scope(&self, group: &Group, issue: &Issue) -> bool {
        self.unlisted(group, issue).is_none() && !self.project_leaving(issue)
    }

    /// Whether `group` may take `issue` on: it is in its scope, and the
    /// configuration still lists the group ([`Event::GroupRemoved`]). A leaving
    /// group's issues in the loop stay in its scope and finish.
    pub(crate) fn takes(&self, group: &Group, issue: &Issue) -> bool {
        !group.leaving
            && self.in_scope(group, issue)
            && self.serves(group, issue)
            && self
                .issues
                .values()
                .filter(|parent| parent.pieces.contains(&issue.id))
                .all(|parent| parent.group.as_ref() == Some(&group.id))
    }

    /// What `group` does not list that it would need to for `issue` to be in its
    /// scope, its project or area before its milestone; `None` when it is in scope,
    /// as when the group needs it ([`World::needed_by`]).
    pub(crate) fn unlisted(&self, group: &Group, issue: &Issue) -> Option<Unlisted> {
        match self.unlisted_by_lists(group, issue) {
            Some(Unlisted::Milestone(_) | Unlisted::NoMilestone)
                if self.needed_by(group, issue) =>
            {
                None
            }
            unlisted => unlisted,
        }
    }

    /// Whether `group` takes `issue` because work depends on it: `issue` is open,
    /// in a project or area `group` covers, no group's lists take it, and an open
    /// issue some group's lists take depends on it, directly or through others.
    pub(crate) fn needed_by(&self, group: &Group, issue: &Issue) -> bool {
        let by_milestone = |g: &Group, i: &Issue| {
            matches!(
                self.unlisted_by_lists(g, i),
                Some(Unlisted::Milestone(_) | Unlisted::NoMilestone)
            )
        };
        let claimed = |i: &Issue| {
            self.groups
                .values()
                .any(|g| self.unlisted_by_lists(g, i).is_none())
        };
        if issue.stage == Stage::Done || !by_milestone(group, issue) || claimed(issue) {
            return false;
        }
        let mut seen = BTreeSet::from([&issue.id]);
        let mut next = vec![&issue.id];
        while let Some(on) = next.pop() {
            let dependents = self
                .issues
                .values()
                .filter(|i| i.stage != Stage::Done && i.blockers().any(|id| id == on));
            for i in dependents {
                if !seen.insert(&i.id) {
                    continue;
                }
                if claimed(i) {
                    return true;
                }
                if self.groups.values().any(|g| by_milestone(g, i)) {
                    next.push(&i.id);
                }
            }
        }
        false
    }

    /// The order `group` works its issues in, as each one's place: the open issues
    /// it holds or would take, ranked by [`World::rank`], each after the open
    /// issues it depends on ([`World::dependencies_first`]).
    pub(crate) fn order(&self, group: &Group) -> BTreeMap<IssueId, usize> {
        let mut open: Vec<&Issue> = self
            .issues
            .values()
            .filter(|i| {
                i.stage != Stage::Done
                    && (i.group.as_ref() == Some(&group.id) || self.in_scope(group, i))
            })
            .collect();
        open.sort_by_key(|i| self.rank(group, i));
        self.dependencies_first(open)
            .into_iter()
            .enumerate()
            .map(|(n, i)| (i.id.clone(), n))
            .collect()
    }

    /// `issues`, in their order, with what each depends on and is still open
    /// moved ahead of it, followed through open issues that are not among them.
    /// A cycle keeps the order it is met in.
    pub(crate) fn dependencies_first<'a>(&'a self, issues: Vec<&'a Issue>) -> Vec<&'a Issue> {
        let among: BTreeSet<&IssueId> = issues.iter().map(|i| &i.id).collect();
        let mut seen = BTreeSet::new();
        let mut out = Vec::with_capacity(issues.len());
        for issue in issues {
            self.after_its_dependencies(issue, &among, &mut seen, &mut out);
        }
        out
    }

    fn after_its_dependencies<'a>(
        &'a self,
        issue: &'a Issue,
        among: &BTreeSet<&IssueId>,
        seen: &mut BTreeSet<&'a IssueId>,
        out: &mut Vec<&'a Issue>,
    ) {
        if !seen.insert(&issue.id) {
            return;
        }
        for id in issue.blockers() {
            if let Some(on) = self.issues.get(id).filter(|on| on.stage != Stage::Done) {
                self.after_its_dependencies(on, among, seen, out);
            }
        }
        if among.contains(&issue.id) {
            out.push(issue);
        }
    }

    /// What `group`'s own lists leave out for `issue` to be in its scope, as
    /// [`World::unlisted`] says without the issues the group needs.
    fn unlisted_by_lists(&self, group: &Group, issue: &Issue) -> Option<Unlisted> {
        let from = &issue.id.project;
        let taken = group.projects.contains(from)
            || group.areas.contains(from)
            || group
                .areas
                .iter()
                .filter_map(|a| self.areas.get(a))
                .any(|a| a.projects.contains(from));
        if !taken {
            return Some(if self.areas.contains_key(from) {
                Unlisted::Area(from.clone())
            } else {
                Unlisted::Project(from.clone())
            });
        }
        match &issue.milestone {
            _ if group.milestones.is_empty() => None,
            Some(m) if group.milestones.contains(m) => None,
            Some(m) => Some(Unlisted::Milestone(m.clone())),
            None => Some(Unlisted::NoMilestone),
        }
    }

    /// A free work folder `may` allows in each of `repos`, in their order and all
    /// on one machine. `None` when no machine has them all. A folder is not free while in use
    /// ([`Self::in_use`]), being removed, owed a switch back, or no longer in the configuration.
    pub(crate) fn free_folders(
        &self,
        repos: &[ProjectId],
        may: impl Fn(&Folder) -> bool,
    ) -> Option<Vec<FolderId>> {
        let (first, others) = repos.split_first()?;
        let in_use = self.in_use();
        let place = |f: &Folder| (f.machine.clone(), f.path.trim_end_matches('/').to_string());
        let taken: BTreeSet<(MachineId, String)> = self
            .folders
            .values()
            .filter(|f| {
                f.holder.is_some()
                    || in_use.contains(&f.id)
                    || f.switch_back.is_some()
                    || f.work.is_some()
            })
            .map(place)
            .chain(self.folders.values().filter_map(|f| {
                f.removing
                    .as_ref()
                    .map(|r| (r.machine.clone(), r.path.trim_end_matches('/').to_string()))
            }))
            .collect();
        let free = || {
            self.folders.values().filter(|f| {
                f.holder.is_none()
                    && !f.leaving
                    && f.removing.is_none()
                    && f.switch_back.is_none()
                    && !in_use.contains(&f.id)
                    && !taken.contains(&place(f))
                    && may(f)
            })
        };
        free().filter(|f| &f.project == first).find_map(|start| {
            std::iter::once(Some(start.id.clone()))
                .chain(others.iter().map(|repo| {
                    free()
                        .find(|f| &f.project == repo && f.machine == start.machine)
                        .map(|f| f.id.clone())
                }))
                .collect()
        })
    }

    /// Whether the configuration lists a work folder on `machine`, which is
    /// how it names the machines it uses; this machine always counts.
    pub fn machine_listed(&self, machine: &MachineId) -> bool {
        self.is_here(machine)
            || self
                .folders
                .values()
                .any(|f| !f.leaving && f.machine == *machine)
    }

    /// The work folders held by an agent that has not ended: an author's stop
    /// may have failed after its issue merged or was closed, and its session may
    /// still change them.
    pub(crate) fn in_use(&self) -> BTreeSet<&FolderId> {
        self.agents
            .values()
            .filter(|a| a.state != AgentState::Ended)
            .flat_map(|a| &a.held)
            .collect()
    }

    /// Takes new issues for refining and starts authors on ready ones; none
    /// while the daemon is held, and none on an issue a person stopped an agent
    /// of ([`World::stopped_by`]).
    fn place_agents(&mut self, workflows: &mut crate::workflow::Pass) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.held {
            return out;
        }
        let groups: Vec<Group> = self.groups.values().cloned().collect();
        for group in &groups {
            if group.does(Step::Refine) {
                out.extend(self.take_for_refining(group, workflows));
            }
            if group.does(Step::Author) {
                out.extend(self.place_authors(group, workflows));
            }
        }
        out
    }

    /// The new issues `group` takes next for refining, in its order: as many as its
    /// `refining_at_once` leaves room for, counted for each machine issues are worked from.
    pub(crate) fn next_refiners(
        &self,
        group: &Group,
        workflows: &mut crate::workflow::Pass,
    ) -> Vec<IssueId> {
        let mut refining: BTreeMap<Option<MachineId>, usize> = BTreeMap::new();
        for i in self.issues.values() {
            if i.group.as_ref() == Some(&group.id) && i.stage == Stage::Refining {
                *refining.entry(self.home_of(i)).or_default() += 1;
            }
        }
        let full = |n: &usize| *n >= group.refining_at_once;
        if !self.several() && refining.values().any(full) {
            return Vec::new();
        }
        let mut new: Vec<&Issue> = self
            .issues
            .values()
            .filter(|i| i.stage == Stage::New && i.group.is_none() && !i.from_outside)
            .filter(|i| {
                !self
                    .pending_creations
                    .iter()
                    .any(|id| self.writes[id].created_issue().as_ref() == Some(&i.id))
            })
            .filter(|i| !self.awaits_home(i))
            .filter(|i| self.takes(group, i))
            .filter(|i| !workflows.blocked(self, i))
            .filter(|i| !self.stopped_issues.contains_key(&i.id))
            .filter(|i| !self.milestone_blocks(i))
            .collect();
        let order = self.order(group);
        new.sort_by_key(|i| (order.get(&i.id).copied().unwrap_or(usize::MAX), &i.id));
        new.into_iter()
            .filter(|i| {
                let n = refining.entry(self.home_of(i)).or_default();
                *n += 1;
                *n <= group.refining_at_once
            })
            .map(|i| i.id.clone())
            .collect()
    }

    /// Takes the new issues `group` covers for refining, as many as its
    /// `refining_at_once` leaves room for, and starts their refiners: in the
    /// group's order, each after the issues it depends on.
    fn take_for_refining(
        &mut self,
        group: &Group,
        workflows: &mut crate::workflow::Pass,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        for id in self.next_refiners(group, workflows) {
            if let Some(i) = self.issues.get_mut(&id) {
                i.group = Some(group.id.clone());
                i.stage = Stage::Refining;
                if self.initial_command(&id, workflows) {
                    continue;
                }
                self.start_session(&id, Step::Refine, workflows);
                out.push(Effect::StartAgent {
                    group: group.id.clone(),
                    role: Role::Refiner,
                    issue: id,
                    folder: None,
                });
            }
        }
        out
    }

    /// Places an author on each ready issue `group` authors once a work folder is
    /// free in every repository it changes. The author starts only once its folder
    /// is prepared for the issue ([`Effect::Prepare`]).
    fn place_authors(
        &mut self,
        group: &Group,
        workflows: &mut crate::workflow::Pass,
    ) -> Vec<Effect> {
        let mut out = Vec::new();
        {
            let mut ready: Vec<&Issue> = self
                .issues
                .values()
                .filter(|i| {
                    i.stage == Stage::Ready
                        && workflows.author_allowed(self, i)
                        && !i.publication.comparing
                        && i.finding().is_none()
                        && i.pending_command().is_none()
                        && i.pieces.is_empty()
                        && self.stage_group(i, Step::Author).as_ref() == Some(&group.id)
                        && !self.stopped_issues.contains_key(&i.id)
                        && !self.milestone_blocks(i)
                        && self.start_waits(group, i).is_empty()
                })
                .collect();
            let order = self.order(group);
            ready.sort_by_key(|i| (order.get(&i.id).copied().unwrap_or(usize::MAX), &i.id));
            let ready: Vec<IssueId> = ready.iter().map(|i| i.id.clone()).collect();
            for id in ready {
                let Some(mut picked) = self
                    .issues
                    .get(&id)
                    .and_then(|i| self.author_folders_in(i, workflows))
                else {
                    continue;
                };
                for f in &picked {
                    if let Some(f) = self.folders.get_mut(f) {
                        f.holder = Some(id.clone());
                    }
                }
                if let Some(i) = self.issues.get_mut(&id) {
                    let first = picked.remove(0);
                    i.folder = Some(first.clone());
                    i.other_folders = picked;
                    i.stage = Stage::Working;
                    i.group = Some(group.id.clone());
                }
                self.start_session(&id, Step::Author, workflows);
                out.extend(self.author_start(&group.id, &id));
            }
        }
        out
    }

    /// What starting the author of `issue`, which `group` holds, takes now: a
    /// preparation for each of its folders that is not ready for it, else the
    /// author's start in its first folder.
    pub(crate) fn author_start(&self, group: &GroupId, issue: &IssueId) -> Vec<Effect> {
        let Some(i) = self.issues.get(issue) else {
            return Vec::new();
        };
        let mut unready = Vec::new();
        let mut reading = BTreeSet::new();
        for id in i.folder.iter().chain(&i.other_folders) {
            let Some(f) = self.folders.get(id) else {
                continue;
            };
            if f.ready_for(issue) {
                continue;
            }
            if self.reads_issue_branches
                && matches!(f.kind, FolderKind::Worktree { .. })
                && !i.branches_checked.contains(&f.project)
            {
                if reading.insert(&f.project) {
                    unready.push(Effect::ReadIssueBranches {
                        issue: issue.clone(),
                        project: f.project.clone(),
                    });
                }
            } else {
                unready.push(Effect::Prepare {
                    issue: issue.clone(),
                    folder: id.clone(),
                });
            }
        }
        if !unready.is_empty() {
            return unready;
        }
        vec![Effect::StartAgent {
            group: group.clone(),
            role: Role::Author,
            issue: issue.clone(),
            folder: i.folder.clone(),
        }]
    }
}

#[cfg(test)]
#[path = "world_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[path = "world_settings_tests.rs"]
mod settings_scope;

#[cfg(test)]
#[path = "world_states_tests.rs"]
mod states;

#[cfg(test)]
#[path = "world_stops_tests.rs"]
mod stops;

#[cfg(test)]
#[path = "world_moves_tests.rs"]
mod moves;

#[cfg(test)]
#[path = "world_channel_tests.rs"]
mod channel;

#[cfg(test)]
#[path = "world_removal_tests.rs"]
mod removal;

#[cfg(test)]
#[path = "world_stages_tests.rs"]
mod stages_run;

#[cfg(test)]
#[path = "world_switch_back_tests.rs"]
mod switch_back;

#[cfg(test)]
#[path = "world_escalation_tests.rs"]
mod escalation;

#[cfg(test)]
#[path = "world_resume_tests.rs"]
mod resume;

#[cfg(test)]
#[path = "world_handover_tests.rs"]
mod handover;

#[cfg(test)]
#[path = "world_rounds_tests.rs"]
mod rounds;

#[cfg(test)]
#[path = "world_one_round_tests.rs"]
mod one_round;

#[cfg(test)]
#[path = "world_revision_tests.rs"]
mod revision;

#[cfg(test)]
#[path = "world_slots_tests.rs"]
mod slots;

#[cfg(test)]
#[path = "world_main_red_tests.rs"]
mod main_red_tests;
