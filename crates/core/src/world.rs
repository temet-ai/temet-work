//! The work loop: state built from events, and the effects each event asks for.
//!
//! [`World::apply`] takes one event, changes the state and returns what the daemon
//! must do. After every event the loop places work: it takes the next issue for
//! refining and starts an author on a ready issue when a work folder of its
//! project is free, on the machine its `machine` setting names, and the issues it
//! depends on are done. An issue that leaves its group's scope gets no new agent,
//! fix, review or merge until it comes back ([`World::paused`]). Nothing here
//! reads a clock, a file or the network, so the same events always give the same
//! state.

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
use crate::tests_changed::TestReport;
use crate::view::StateWord;

/// What [`World::missing`] finds.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Missing {
    /// The agents to start.
    pub start: Vec<Effect>,
    /// Issues it gave up starting agents for, in a line each.
    pub given_up: Vec<String>,
}

/// The machine an agent runs on when its project has no work folder.
pub const LOCAL: &str = "local";

/// How many agents of one role whose programs were lost one issue may wait on,
/// for each start the `starts` setting allows, before [`World::missing`] gives
/// up on it. Such ends do not use up `starts`, so a reboot costs no start, but
/// a program lost at the same point every run, as to an out-of-memory kill, is
/// started at most three times `starts` (nine by default).
pub const LOST_PER_START: u64 = 3;

/// How soon after its start, in milliseconds, an agent that resumed a lost
/// agent's session may itself be lost for its session to be started fresh
/// rather than resumed again: a session whose program is lost again within five
/// minutes of its resume is likely what loses it.
pub const RESUME_LOST_WITHIN_MS: u64 = 5 * 60 * 1000;

/// What a world counts so the ids it hands out are never handed out twice.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Counters {
    /// How many agents of each role it has started.
    #[serde(default)]
    pub agents: BTreeMap<Role, u64>,
    /// The highest decision number made.
    #[serde(default)]
    pub last_decision: u64,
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

    /// The number the next decision takes.
    pub fn next_decision(&self) -> u64 {
        let held = self.decisions.keys().next_back().map_or(0, |d| d.0);
        self.decision_number(held.max(self.counters.last_decision) + 1)
    }
}

/// Everything the loop knows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct World {
    /// The log's id, once the log has one.
    pub log: Option<String>,
    /// Projects by id.
    pub projects: BTreeMap<ProjectId, Project>,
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
    /// The `model.<runtime>` an older log's last plain `model` at each scope and
    /// role was bound to, so its next plain change there takes that value away
    /// after the global runtime has changed. Built from the log as it replays.
    pub plain_models: BTreeMap<(Scope, Option<Role>), String>,
    /// What each project's own `.temet-work/config.toml` said at the head of its
    /// default branch, as last read ([`Event::ProjectFileRead`]).
    pub project_files: BTreeMap<ProjectId, crate::files::ProjectFileState>,
    /// What the build's services offer for the settings that name one, put in by
    /// the host. It is not built from events.
    pub catalog: BTreeMap<String, crate::settings::Choice>,
    /// Each runtime's check of what an agent's input box shows, by runtime id,
    /// for the runtimes that have one, put in by the host. It is not built from
    /// events.
    pub input_checks: BTreeMap<String, crate::launch::InputCheck>,
    /// The open milestones each project's or area's tracker last listed, with
    /// each one's due date as `YYYY-MM-DD` when the tracker gives one.
    pub milestones: BTreeMap<ProjectId, BTreeMap<MilestoneId, Option<String>>>,
    /// Each project's and area's web addresses, put in by the host after each batch
    /// from what the parts give. It is not built from events.
    pub addresses: BTreeMap<ProjectId, Addresses>,
    /// The address git clones each project's repository from, put in by the
    /// host after each batch from what the parts give
    /// ([`crate::Part::clone_addresses`]): a work folder whose checkout is
    /// missing is cloned from it ([`crate::model::Folder::clones`]). It is not
    /// built from events.
    pub clone_addresses: BTreeMap<ProjectId, String>,
    /// The daemon's folder, beside its event log, holding one folder per project
    /// that the project's readers run in ([`World::readers_folder`]). Set by the
    /// daemon at start, not by events; none runs readers in no folder.
    pub readers: Option<std::path::PathBuf>,
    /// The daemon's folder of worktrees, beside its event log: a project's
    /// `authors = N` worktrees are `<this>/<project>/<n>` on each machine with
    /// a checkout of it (decision 126). Put in by the daemon at start; none
    /// for the default under `$XDG_STATE_HOME/temet-work`.
    pub worktrees: Option<std::path::PathBuf>,
    /// This machine as another machine reaches it over SSH (`daemon_host` in the
    /// configuration): an agent started on another machine reports back to it.
    /// Put in by the daemon at start and each time it reads the configuration
    /// again ([`crate::Host::set_daemon_host`]); it is not built from events.
    /// None starts no agent on another machine.
    pub daemon_host: Option<String>,
    /// When each issue last changed, from the times events were applied at.
    pub updated: Updated,
    /// Whether a person has held the daemon (`temet-work hold`, or
    /// `temet-workd --hold`) and not resumed it. While held, no issue is taken
    /// for refining, no author is placed, no investigation starts, every issue is
    /// paused ([`World::paused`]) and nothing waits on an investigator or an
    /// agent of a paused issue ([`World::waiting_on`]). Agents at work finish
    /// their turn, and an issue with a pull request merged still merges the
    /// rest.
    pub held: bool,
    /// When the hold began, in milliseconds since 1970: the time its event was
    /// applied at ([`World::apply_at`]). None while the daemon is not held, and
    /// in a world replayed without times.
    pub held_since: Option<u64>,
    /// The agents a person stopped (`temet-work stop AGENT`), each with when,
    /// in milliseconds since 1970: the time its event was applied at
    /// ([`World::apply_at`]); none in a world replayed without times. Nothing
    /// waits on such an agent ([`World::waiting_on`]), nothing is told to it,
    /// and its stop is asked for until it ends ([`World::missing`]). It stays
    /// stopped after its issue is started again.
    pub person_stops: BTreeMap<AgentId, Option<u64>>,
    /// The issues a person stopped an agent of and has not started again
    /// (`temet-work start ISSUE`), each with the first agent stopped on it since
    /// it last started. No agent starts on such an issue
    /// ([`World::stopped_by`]); its other agents carry on, and its merge is still
    /// asked for.
    pub stopped_issues: BTreeMap<IssueId, AgentId>,
    /// The state of each project's channel that is followed
    /// ([`Event::ChannelChanged`]): connected or lost. A project whose channel is
    /// off is not listed.
    pub channels: BTreeMap<ProjectId, crate::model::Channel>,
    /// The writes outside clients asked for, by their ids
    /// ([`crate::write`]), finished ones among them, so an id sent again
    /// makes nothing.
    pub writes: BTreeMap<String, crate::write::WriteRecord>,
    /// Each project that left the configuration and has gone
    /// ([`World::drop_left`]), as it was when it went, until the file lists it
    /// again. Its last issues' close is asked for in the event that takes it
    /// out, so the tracker still finds where to close them. Status, scope and
    /// sync never read it. Built from the log as it replays.
    pub gone: BTreeMap<ProjectId, Project>,
    /// How many events have been applied.
    pub applied: u64,
    /// When each agent's state word changed, from the times events were
    /// applied at ([`World::apply_at`]); a world replayed without times has
    /// none.
    pub activity: Activity,
    /// Each live agent's latest reading of its session, put in by the host
    /// after each batch from what the parts give. It is not built from events:
    /// a live agent's reading is not logged, so a restart reads them again. The
    /// last one of an agent that ends is, as [`Event::AgentUsed`], built by the
    /// host from this map just before the end ([`crate::used::at_end`]).
    pub readings: BTreeMap<AgentId, Reading>,
    /// The program that reads each live agent's session on its machine, for an
    /// agent whose runtime has a reader, put in by the host after each batch
    /// from what the parts give. It is not built from events.
    pub usage_programs: BTreeMap<AgentId, Program>,
    /// The gigabytes that must stay free on the disk that holds each machine's
    /// work folders (`disk_free_min` in the machine file's `[[machine]]`). Put
    /// in by the daemon at start and each time it reads the configuration
    /// again ([`crate::Host::set_disk_limits`]); it is not built from events. A
    /// machine not listed has no limit.
    pub disk_limits: BTreeMap<MachineId, u64>,
    /// The latest reading of the free space on the disk that holds each
    /// machine's work folders, put in by the host after each batch from what
    /// the parts give. It is not built from events and is not logged. Below its
    /// limit a machine starts no new agent ([`World::waits_for_disk`]).
    pub disk_free: BTreeMap<MachineId, crate::model::DiskReading>,
    /// The usage limits accounts have hit, by account: recorded from an
    /// agent's limit error ([`Event::AgentChanged`]) and ended by
    /// [`Event::LimitReset`], so built from the log and kept in the store. No
    /// agent starts on a limited account ([`World::waits_for_limit`]).
    pub limits: BTreeMap<crate::model::Account, crate::model::Limit>,
    /// Account turn failures and recovery attempts, rebuilt from events and stored.
    pub health: BTreeMap<crate::model::Account, crate::outage::Health>,
    /// The usage windows each account's runtime last reported, by account and
    /// by the window's length in minutes ([`Event::UsageRead`]), so built from
    /// the log and kept in the store ([`crate::usage`]).
    pub usage: BTreeMap<crate::model::Account, crate::usage::Windows>,
    /// The accounts the machine file declares, by name ([`Event::AccountSet`],
    /// [`Event::AccountRemoved`]), so built from the log and kept in the
    /// store. The `account` setting names those an agent may start under
    /// ([`crate::accounts`]).
    pub account_folders: BTreeMap<String, crate::model::AccountFolder>,
    /// The corpus variants the machine file declares, by name
    /// ([`Event::VariantSet`], [`Event::VariantRemoved`]), so built from the log
    /// and kept in the store. The `variant` setting names the one a role's
    /// agents run ([`crate::variants`]).
    pub variants: BTreeMap<String, crate::variants::Variant>,
    /// The daemon's folder of variant config folders, beside its event log: an
    /// agent that runs a variant with config or work pieces gets
    /// `<this>/<its id>`, built on its machine. Put in by the daemon at start;
    /// it is not built from events. None builds no folder, so such a variant
    /// cannot start.
    pub variant_folders: Option<std::path::PathBuf>,
    /// The program that checks each declared account's sign-in on its
    /// machine, for an account whose runtime has a check, put in by the host
    /// after each batch from what the parts give
    /// ([`crate::Part::sign_in_programs`]). It is not built from events.
    pub sign_in_programs: BTreeMap<crate::model::Account, Program>,
    /// The program that reads each account's usage windows on its machine, for
    /// each account with a live agent whose runtime has a reader, put in by
    /// the host after each batch from what the parts give
    /// ([`crate::Part::account_programs`]). It is not built from events.
    pub account_programs: BTreeMap<crate::model::Account, Program>,
    /// When the runtime last gave each account's window, as the runner part's
    /// reads found it ([`crate::Part::usage_confirmed`]), by account and the
    /// window's length in minutes. Put in by the host after each batch and not
    /// logged: the log records a window only when its figures change.
    pub usage_confirmed: BTreeMap<(crate::model::Account, u32), u64>,
    /// The daemon's clock at the latest batch, with its time zone's offset,
    /// for what `status` shows ([`crate::usage::Clock`]). It is not built from
    /// events.
    pub clock: crate::usage::Clock,
    /// Each machine's build slots, from the machine file's `[[machine]]`
    /// ([`Event::MachineSet`]): the most issues whose author or reviewer builds
    /// there at once. A machine not listed has no limit.
    pub slots: BTreeMap<MachineId, usize>,
    /// The machine each issue holds a build slot on, while its author or its
    /// reviewer builds ([`World::settle_slots`]). Built from events alone, so a
    /// replay gives out the same slots.
    pub slot_holders: BTreeMap<IssueId, MachineId>,
    /// The done issues whose plan and review rounds the store keeps but this
    /// world was not loaded with ([`crate::objects::HeldOut`]): nothing the
    /// loop decides reads them, and `temet-work issue` reads them from the
    /// store. A reopen drops an issue from it, and the store drops what it
    /// held. Empty for a world replayed from events.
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
    /// When each held client lease on a project this daemon keeps the leases
    /// of lapses, as its holder last took or renewed it
    /// ([`crate::leases::Terms`]): kept in memory only, so a renewal writes
    /// nothing.
    pub lease_terms: crate::leases::Terms,
    /// The claims this daemon holds in a store it shares with other daemons
    /// ([`crate::claims::Claims`]), put in by the daemon; not built from
    /// events and not kept. `None` for a lone daemon, which writes and
    /// decides everything.
    pub claims: Option<crate::claims::Claims>,
    /// When temet-work linked each issue as blocked by another, by (issue, the
    /// issue it waits for), from [`Event::DependencyLinked`]: what the tracker
    /// part keeps against a sync whose list lacks the link yet. Built from the
    /// events this daemon applied and not kept, so a restart forgets them,
    /// which only ends that wait early.
    pub links_made: BTreeMap<(IssueId, IssueId), u64>,
}

/// When each issue last changed: the time of the last event after which its
/// record differed. Only events applied with a time ([`World::apply_at`]) set
/// one; a world replayed without times has none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Updated {
    /// The time, in milliseconds since 1970, by issue.
    at: BTreeMap<IssueId, u64>,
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

    /// The times a store kept, with each issue marked as it is now, as after
    /// the last event applied to it.
    pub(crate) fn restore(at: BTreeMap<IssueId, u64>, issues: &BTreeMap<IssueId, Issue>) -> Self {
        let marks = issues.iter().map(|(id, i)| (id.clone(), mark(i))).collect();
        Self { at, marks }
    }

    /// Marks every issue as it is now, and stamps `at_ms` on each whose mark
    /// changed, when there is a time.
    fn note(&mut self, issues: &BTreeMap<IssueId, Issue>, at_ms: Option<u64>) {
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
            if let (true, Some(at)) = (changed, at_ms) {
                self.at.insert(id.clone(), at);
            }
        }
    }
}

/// A mark of an issue's record: two records with different marks differ. Text
/// that changes only together with the issue's stage or with a count, its plan,
/// what it is to fix, its review points and the author's replies, is marked by
/// its count, so marking every issue after every event stays cheap. The checks'
/// and points' states are short, so they are marked whole.
fn mark(i: &Issue) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    (&i.id, &i.title, &i.milestone, &i.depends_on, i.order).hash(&mut h);
    (i.stage, &i.group, &i.folder, &i.other_folders).hash(&mut h);
    i.plan
        .as_ref()
        .map(|p| (p.checks.len(), p.repos.len(), p.settings.len()))
        .hash(&mut h);
    (i.review_ok, i.checks_ok, &i.pulls, &i.merged, i.fix.len()).hash(&mut h);
    (&i.branches, &i.closed).hash(&mut h);
    (i.told, i.fix_keeps_round, i.round, i.closed_by_loop).hash(&mut h);
    let replies: usize = i.reviews.iter().map(|r| r.replies.len()).sum();
    (i.has_merged, i.review_waived, i.reviews.len(), replies).hash(&mut h);
    for c in i.plan.iter().flat_map(|p| &p.checks) {
        c.state.hash(&mut h);
    }
    for r in &i.reviews {
        r.states.hash(&mut h);
    }
    i.moved.hash(&mut h);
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
    /// they asked for. A world that already holds the build's catalog binds an
    /// older log's plain model to the build's default runtime where the log had
    /// set no global one.
    pub fn replay_onto<'a>(
        mut self,
        events: impl IntoIterator<Item = &'a Event>,
    ) -> (Self, Vec<Effect>) {
        let mut effects = Vec::new();
        for event in events {
            effects.extend(self.apply(event));
        }
        (self, effects)
    }

    /// Builds the state from events in order onto this world, each applied at
    /// the time it was logged with ([`World::apply_at`]), with every effect they
    /// asked for. A log replayed this way gives each issue the time it last
    /// changed, the same as when its events were first applied.
    pub fn replay_at<'a>(
        mut self,
        events: impl IntoIterator<Item = (u64, &'a Event)>,
    ) -> (Self, Vec<Effect>) {
        let mut effects = Vec::new();
        for (at_ms, event) in events {
            effects.extend(self.apply_at(at_ms, event));
        }
        (self, effects)
    }

    /// Applies one event and returns what the daemon must do. It gives no issue
    /// a time it changed: [`World::apply_at`] does.
    pub fn apply(&mut self, event: &Event) -> Vec<Effect> {
        self.record_limit(None, event);
        self.record_outage(None, event);
        let out = self.change(event);
        self.updated.note(&self.issues, None);
        self.note_activity(event, None);
        out
    }

    /// Applies one event that happened at `at_ms`, in milliseconds since 1970,
    /// and returns what the daemon must do. Each issue whose record it changed
    /// last changed at `at_ms`; an event that changes no issue leaves the times
    /// alone. A hold applied at `at_ms` began then ([`World::held_since`]), and
    /// so did a person's stop of an agent ([`World::person_stops`]).
    pub fn apply_at(&mut self, at_ms: u64, event: &Event) -> Vec<Effect> {
        let new_note = match event {
            Event::NoteWritten { note } if !self.notes.contains_key(&note.id) => {
                Some(note.id.clone())
            }
            _ => None,
        };
        self.record_limit(Some(at_ms), event);
        self.record_outage(Some(at_ms), event);
        let mut out = self.change(event);
        self.updated.note(&self.issues, Some(at_ms));
        self.note_activity(event, Some(at_ms));
        if *event == Event::Held && self.held_since.is_none() {
            self.held_since = Some(at_ms);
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
            // An issue's first start and an experiment's start and end are
            // kept on the one clock every daemon applies them at.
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
        // A new note written in a session is offered to a part that keeps
        // session notes.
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
    /// changed. Only an agent's start, a change of its state, its terminal not
    /// starting and a `continue` change an agent's state.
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
        if let Some(f) = agent.folder.as_ref().and_then(|f| self.folders.get(f)) {
            return Some(std::path::PathBuf::from(&f.path));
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
    fn change(&mut self, event: &Event) -> Vec<Effect> {
        self.applied += 1;
        let due_before = self.switch_backs_due();
        let mut out = Vec::new();
        match event {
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
                        removing: None,
                        switch_back: None,
                        clones: false,
                    });
                // A folder that moved keeps the issue that holds it; one that
                // moved or changed kind is prepared again for that issue. Nor
                // is it switched back: what is at its new place was never
                // prepared for the issue that owed the switch back.
                if f.path != *path || f.machine != *machine || f.kind != *kind {
                    f.prepared = None;
                    f.prepared_commit = None;
                    f.switch_back = None;
                }
                f.project = project.clone();
                f.machine = machine.clone();
                f.path = path.clone();
                f.kind = kind.clone();
                // Listed again. A worktree being removed stays out of use until
                // its removal is in, so no preparation races the removal.
                f.leaving = false;
            }
            Event::FolderClones { folder, clones } => {
                if let Some(f) = self.folders.get_mut(folder) {
                    f.clones = *clones;
                }
            }
            Event::WorktreeRemoved { folder } | Event::WorktreeLeft { folder } => {
                if let Some(f) = self.folders.get_mut(folder)
                    && f.removing.take().is_some()
                {
                    // Gone from disk, or given up: it goes too, unless the
                    // configuration lists it again, and then it is free and
                    // made anew.
                    f.prepared = None;
                    f.prepared_commit = None;
                    if f.leaving {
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
            Event::FolderPrepared {
                folder,
                issue,
                commit,
            } => {
                // Only for the issue that holds it now: a late report for one
                // that has let it go is history.
                if let Some(f) = self.folders.get_mut(folder)
                    && f.holder.as_ref() == Some(issue)
                {
                    f.prepared = Some(issue.clone());
                    f.prepared_commit = commit.clone();
                }
                // Its author starts once every folder it holds is ready.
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
            Event::Landed { project, upto, .. } => {
                if self.projects.contains_key(project) {
                    self.project_files
                        .entry(project.clone())
                        .or_default()
                        .landed = Some(upto.clone());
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
                // Older logs: `ci` as a project-level setting. The deploy, verify
                // and run_in it also held are no longer read.
                if self.projects.contains_key(project) {
                    let scope = Scope::Project(project.clone());
                    match ci.filter(|c| !c).map(Value::Flag) {
                        Some(v) => self.put(&scope, None, "ci", &v, FILE),
                        None => {
                            self.settings.remove(&(scope, None, "ci".to_string()));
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
                // Older logs hold plain models: each is the global runtime's here,
                // and replaces the plain model set before at that place.
                let bound = self.bound_key(key);
                if settings::retired(key) {
                    // An older log's deploy, verify or run_in: no longer read.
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
                // An older log's plain unset takes away the model its plain set
                // there was bound to; with none, the global runtime's here.
                let bound = self.bound_key(key);
                if settings::retired(key) {
                    // An older log's deploy, verify or run_in: no longer read.
                } else if let Some(role) = settings::kept_role(scope, *role, &bound, by) {
                    let plain = (key == "model")
                        .then(|| self.drop_plain_model(scope, role, by))
                        .flatten();
                    self.overturn_agents_value(scope, role, &bound, by);
                    self.settings
                        .remove(&(scope.clone(), role, plain.unwrap_or(bound)));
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
                // Older logs: a group's model, as a plain model on what it works
                // on, for the runtime that is global here.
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
                issue,
                title,
                milestone,
                depends_on,
                order,
                closed,
            } => {
                let entry = self.issues.entry(issue.clone()).or_insert_with(|| Issue {
                    id: issue.clone(),
                    title: String::new(),
                    milestone: None,
                    depends_on: Vec::new(),
                    order: 0,
                    stage: Stage::New,
                    group: None,
                    folder: None,
                    other_folders: Vec::new(),
                    plan: None,
                    review_ok: false,
                    checks_ok: None,
                    pulls: BTreeMap::new(),
                    merged: BTreeSet::new(),
                    branches: BTreeMap::new(),
                    heads: BTreeMap::new(),
                    closed: BTreeMap::new(),
                    fix: Vec::new(),
                    told: false,
                    fix_keeps_round: false,
                    round: 0,
                    closed_by_loop: false,
                    was_open: false,
                    has_merged: false,
                    review_waived: false,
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
                    tests: None,
                    revised_from: BTreeMap::new(),
                    tells_from: 0,
                });
                entry.was_open |= !*closed;
                entry.title = title.clone();
                entry.milestone = milestone.clone();
                entry.depends_on = depends_on.clone();
                entry.order = *order;
                if !*closed && entry.stage == Stage::Done && !entry.closed_by_loop {
                    // Closed in the tracker, now reopened there: work it again.
                    // The plan and rounds it had are gone, here and in the store.
                    self.held_out.remove(issue);
                    entry.stage = Stage::New;
                    entry.group = None;
                    entry.plan = None;
                    entry.review_ok = false;
                    entry.checks_ok = None;
                    entry.pulls.clear();
                    entry.merged.clear();
                    entry.branches.clear();
                    entry.closed.clear();
                    entry.has_merged = false;
                    entry.fix.clear();
                    entry.review_waived = false;
                    entry.reviews.clear();
                    entry.send_backs = 0;
                    entry.escalations.clear();
                    // Measured again when it merges again; it started once.
                    entry.measured = None;
                }
                // A pull request that closes its issue on merge, when only the
                // first of several merged, must not finish it: the loop closes it
                // itself when the last one merges.
                if *closed && entry.stage != Stage::Done && !entry.finishing() {
                    entry.stage = Stage::Done;
                    let folders = entry.take_folders();
                    // Closed in the tracker while agents worked on it: stop them.
                    // No other author is given the folders until this issue's
                    // author has ended (`World::in_use`).
                    out.extend(
                        self.agents
                            .values()
                            .filter(|a| {
                                a.issue.as_ref() == Some(issue) && a.state != AgentState::Ended
                            })
                            .map(|a| Effect::StopAgent {
                                agent: a.id.clone(),
                            }),
                    );
                    // As after the loop's own merge: a person may have merged
                    // the pull request on the code host, which closed the issue.
                    self.owe_switch_backs(issue, &folders);
                    self.release(folders, &mut out);
                }
            }
            Event::MilestoneSynced {
                project,
                milestone,
                due,
                open,
            } => {
                let listed = self.milestones.entry(project.clone()).or_default();
                if *open {
                    listed.insert(milestone.clone(), due.clone());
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
                runtime,
                model,
                session_id,
                effort,
                brief,
                base,
                issue_text,
            } => {
                if !self.agents.contains_key(agent) {
                    *self.counters.agents.entry(*role).or_default() += 1;
                }
                // An author holds its issue's folders, one per repository; an
                // older log's author may name none of them.
                // Started while its stage needs no agent of its role and a
                // message waits for the role: it resumed a session to hear it.
                let called = issue
                    .as_ref()
                    .and_then(|id| self.issues.get(id))
                    .is_some_and(|i| {
                        !self.needs(i, *role) && !self.unheard(&i.id, *role).is_empty()
                    });
                let held = match issue.as_ref().and_then(|id| self.issues.get(id)) {
                    _ if *role != Role::Author => Vec::new(),
                    Some(i) if folder.is_none() || *folder == i.folder => {
                        i.folder.iter().chain(&i.other_folders).cloned().collect()
                    }
                    _ => folder.iter().cloned().collect(),
                };
                self.agents.insert(
                    agent.clone(),
                    Agent {
                        id: agent.clone(),
                        group: group.clone(),
                        role: *role,
                        issue: issue.clone(),
                        machine: machine.clone(),
                        folder: folder.clone(),
                        held,
                        state: AgentState::Idle,
                        started: self.applied,
                        secret_digest: secret_digest.clone(),
                        continued: None,
                        ended_waited_on: false,
                        lost_waited_on: false,
                        runtime: runtime.clone(),
                        model: model.clone(),
                        moved_from: None,
                        assigned_at: None,
                        briefed: false,
                        unassigned: false,
                        session_id: session_id.clone(),
                        resumed_from: None,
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
                        worked_since_heard: false,
                        stopped_idle: false,
                    },
                );
                if let Some(id) = issue {
                    self.keep_start_texts(id, brief.iter().chain(issue_text).cloned());
                }
                // The issue's first agent starts it, for the group it was
                // started for; then it joins that group's open trial, if any.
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
                // A new agent hears what its stage needs in its brief; a new
                // reviewer judges the change as it is now. One that starts
                // while CI runs, as on a commit pushed after the loop asked for
                // it, has not heard of a head CI passed on: it hears the round
                // once CI has ([`Event::ChecksFinished`]).
                if let Some(i) = issue.as_ref().and_then(|id| self.issues.get_mut(id))
                    && i.to_tell() == Some(*role)
                {
                    if *role == Role::Reviewer {
                        i.revised_from.clear();
                        i.told = i.checks_ok == Some(true);
                    } else {
                        i.told = true;
                    }
                }
            }
            Event::Told { issue, upto } => {
                // A message written before a head changed in review, or before
                // CI failed on one, was about an older head: its arrival tells
                // nothing the stage needs now, and the message about the
                // latest head follows it.
                if let Some(i) = self.issues.get_mut(issue)
                    && (*upto == 0 || *upto >= i.tells_from)
                {
                    i.told = true;
                    // The agent the stage needs heard the notes written up to
                    // when its message was written. A reviewer has heard of the
                    // head it judges.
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
            Event::WorkflowSet { workflow } => {
                // An older set never replaces a newer one, from whichever
                // daemon it came.
                if self
                    .workflows
                    .get(&workflow.issue)
                    .is_none_or(|kept| kept.at_ms <= workflow.at_ms)
                {
                    self.workflows
                        .insert(workflow.issue.clone(), workflow.clone());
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
            Event::NoteWritten { note } => {
                if !self.notes.contains_key(&note.id) {
                    let mut kept = note.clone();
                    kept.at = self.applied;
                    self.notes.insert(kept.id.clone(), kept);
                }
            }
            Event::MessageSent { message } => {
                let at = self.applied;
                let list = self.issues.get_mut(&message.issue).map(|i| &mut i.messages);
                if let Some(list) = list
                    && !list.iter().any(|m| m.n == message.n)
                {
                    let mut kept = message.clone();
                    kept.at = at;
                    kept.heard_by = None;
                    kept.not_heard = None;
                    list.push(kept);
                    out.extend(self.deliveries(&message.issue));
                }
            }
            Event::MessageHeard {
                issue,
                message,
                agent,
                resumed,
            } => {
                let heard = self
                    .issues
                    .get_mut(issue)
                    .and_then(|i| i.messages.iter_mut().find(|m| m.n == *message))
                    .filter(|m| m.heard_by.is_none());
                if let Some(m) = heard {
                    m.heard_by = Some(agent.clone());
                    m.not_heard = None;
                    // Its turn on the message is still to come; a resumed
                    // session's first prompt began the turn it is in.
                    if !resumed && let Some(a) = self.agents.get_mut(agent) {
                        a.worked_since_heard = false;
                    }
                }
            }
            Event::MessageNotHeard {
                issue,
                message,
                why,
            } => {
                if let Some(m) = self
                    .issues
                    .get_mut(issue)
                    .and_then(|i| i.messages.iter_mut().find(|m| m.n == *message))
                    .filter(|m| m.heard_by.is_none())
                {
                    m.not_heard = Some(why.clone());
                }
            }
            Event::AgentChanged { agent, state, lost } => {
                let waited_on = self.agents.get(agent).is_some_and(|a| {
                    self.waiting_on(a)
                        && !self
                            .account_of(a)
                            .is_some_and(|account| self.account_failing(&account))
                });
                // An ended session stays ended: an update already on its way when it
                // was stopped must not bring it back.
                if let Some(a) = self.agents.get_mut(agent)
                    && a.state != AgentState::Ended
                {
                    a.state = state.clone();
                    let ended = *state == AgentState::Ended && waited_on;
                    a.ended_waited_on = ended && !lost;
                    a.lost_waited_on = ended && *lost;
                    if matches!(state, AgentState::Working { .. }) {
                        a.worked_since_heard = true;
                    }
                }
                // One started to hear a message has had its turn on it.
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
            // Its terminal never ran, so it is no try at the step: its end is
            // counted toward no limit, and a fresh agent takes its place. An
            // investigator's investigation goes on with a fresh id, which
            // `missing` asks to start, as it does for one never started.
            Event::AgentNotStarted { agent, why } => {
                if let Some(a) = self.agents.get_mut(agent)
                    && a.state != AgentState::Ended
                {
                    a.state = AgentState::Ended;
                    a.ended_waited_on = false;
                    a.lost_waited_on = false;
                    a.not_started = true;
                }
                // A session resumed to hear a message that ended at once did
                // not hear it, and cannot: its resume is not tried again.
                for m in self.issues.values_mut().flat_map(|i| &mut i.messages) {
                    if m.heard_by.as_ref() == Some(agent) {
                        m.heard_by = None;
                        m.not_heard = Some(format!(
                            "the session {agent} resumed to hear it ended at once: {why}"
                        ));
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
            // It started fresh, under the id its start named.
            Event::SessionNotResumed { .. } => {}
            Event::AgentUsed {
                agent,
                tokens,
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
                crate::used::record(self, agent, *tokens, *cost_cents);
                let issue = self.agents.get(agent).and_then(|a| a.issue.clone());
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
            Event::Continued { agent, resets_ms } => {
                if let Some(a) = self.agents.get_mut(agent)
                    && a.state != AgentState::Ended
                {
                    a.state = AgentState::Working {
                        doing: String::new(),
                    };
                    a.continued = Some(*resets_ms);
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
            Event::UsageRead { account, window } => self.keep_usage(account, window),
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
            Event::VariantRemoved { id } => {
                self.variants.remove(id);
            }
            Event::LimitReset { account, opens_ms } => {
                // A limit recorded after this one was made, that opens later,
                // stays.
                if self
                    .limits
                    .get(account)
                    .is_some_and(|l| l.opens_ms <= *opens_ms)
                {
                    self.limits.remove(account);
                }
            }
            Event::PlanWritten { issue, plan } => {
                // The refiner's work is done once its plan is in.
                let done = self.stop(issue, &[Role::Refiner]);
                if let Some(i) = self.issues.get_mut(issue)
                    && i.stage == Stage::Refining
                {
                    i.plan = Some(plan.clone());
                    i.stage = Stage::Ready;
                    out.extend(done);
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
                }
            }
            Event::PullRequestReady {
                issue,
                pull,
                pulls,
                replies,
                tests,
            } => {
                let first = self
                    .issues
                    .get(issue)
                    .and_then(|i| self.repos_of(i).into_iter().next());
                if let Some(i) = self.issues.get_mut(issue) {
                    // The author's replies go on the block this ready answers.
                    if i.block_to_answer().is_some()
                        && let Some(r) = i.reviews.last_mut()
                    {
                        r.replies.extend(replies.iter().cloned());
                    }
                    // Older logs name one pull request: the first repository's.
                    let old = pull.clone().zip(first).map(|(n, repo)| (repo, n));
                    for (repo, number) in old
                        .into_iter()
                        .chain(pulls.iter().map(|(r, n)| (r.clone(), n.clone())))
                    {
                        // A new pull request where one merged is a fix that has yet
                        // to merge, on a branch the code host has yet to report.
                        if i.pulls.insert(repo.clone(), number.clone()) != Some(number) {
                            i.merged.remove(&repo);
                            i.branches.remove(&repo);
                            i.heads.remove(&repo);
                            // A person's overturn approved the change on
                            // record, not one in another pull request.
                            i.review_waived = false;
                        }
                        // A reopened or new one takes the place of one a person closed.
                        i.closed.remove(&repo);
                    }
                    let round = match i.stage {
                        Stage::Working => Some(1),
                        Stage::Fixing { round } if i.fix_keeps_round => Some(round),
                        Stage::Fixing { round } => Some(round.saturating_add(1)),
                        _ => None,
                    };
                    if let Some(round) = round {
                        i.stage = Stage::InReview { round };
                        i.round = round;
                        // A person's overturn approved this change: no review, only the checks.
                        i.review_ok = i.review_waived;
                        i.checks_ok = None;
                        i.fix.clear();
                        i.told = false;
                        i.fix_keeps_round = false;
                        i.revised_from.clear();
                        if !i.review_waived {
                            // What the change does to its tests, as the ready
                            // check read it, for the reviewer and the round's
                            // record.
                            i.tests = Some(TestReport {
                                round,
                                changes: tests.as_ref().map(|t| t.changes.clone()),
                                // Empty when the first repository's pull
                                // request was not read.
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
                            // The author reports that every check holds, all at
                            // once; CI checks that now, and the reviewer once CI
                            // has passed ([`Event::ChecksFinished`]). With the
                            // review waived no one will judge them, so they keep
                            // their state.
                            i.set_checks(CheckState::Running);
                            // A round that waits on the plan's bug test starts
                            // once it has run ([`World::waits_for_bug_test`])
                            // and CI has passed, whichever comes last.
                            if i.plan.as_ref().is_some_and(|p| p.bug_test.is_some()) {
                                out.push(Effect::RunBugTest {
                                    issue: issue.clone(),
                                    round,
                                });
                            }
                        }
                    }
                }
            }
            Event::BugTestRan { issue, round, run } => {
                // Only the round that waits on it: a late or repeated run of an
                // earlier round changes nothing.
                let due = self.issues.get(issue).and_then(|i| self.bug_test_due(i));
                if due == Some(*round)
                    && let Some(i) = self.issues.get_mut(issue)
                    && let Some(tests) = i.tests.as_mut()
                {
                    tests.bug = Some(run.clone());
                    // What it shows is the reviewer's to judge: the round starts
                    // whatever the runs found, once CI has passed too; when CI
                    // passes later, its pass starts the round
                    // ([`Event::ChecksFinished`]).
                    if i.checks_ok == Some(true) {
                        out.push(Effect::StartReview {
                            issue: issue.clone(),
                            round: *round,
                        });
                    }
                }
            }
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
            } => {
                let rounds = self.setting_number(issue, None, "review_rounds");
                let person = self.person_merges(issue);
                let arbiter_running = self.running(issue, Role::Arbiter).is_some();
                let reviewer = self.running(issue, Role::Reviewer).map(|a| a.id.clone());
                let ran_as = reviewer.as_ref().and_then(|r| self.ran_as(r));
                let arbiters = self.stop(issue, &[Role::Arbiter]);
                let failed_again = self.failed_again(issue, *round, "review block", false);
                // The author the event before replaced with a fresh one.
                let renewed = self
                    .running(issue, Role::Author)
                    .filter(|a| self.renewed_past(a))
                    .map(|a| a.id.clone());
                if let Some(i) = self.issues.get_mut(issue)
                    && i.stage == (Stage::InReview { round: *round })
                {
                    Self::judge(i, *round, failed.as_deref(), open.as_deref());
                    // An approval settles the blocks before it, and a block takes
                    // back the approvals before it.
                    match verdict {
                        Verdict::Approve => i.settle_blocks(Outcome::BorneOut),
                        Verdict::Block { .. } => i.settle_approvals(Outcome::SentBack),
                    }
                    let points = match verdict {
                        Verdict::Approve => Vec::new(),
                        Verdict::Block { points } => points.clone(),
                    };
                    // The round's record keeps what its change did to its tests.
                    let tests = i.tests.clone().filter(|t| t.round == *round);
                    i.reviews.push(Review {
                        round: *round,
                        reviewer,
                        approve: matches!(verdict, Verdict::Approve),
                        // A point is open until the next round judges it.
                        states: match open {
                            Some(_) => vec![PointState::Open; points.len()],
                            None => Vec::new(),
                        },
                        points,
                        replies: Vec::new(),
                        outcome: None,
                        ran_as,
                        tests,
                    });
                    // The latest verdict counts: a block takes an approval back.
                    i.review_ok = matches!(verdict, Verdict::Approve);
                    match verdict {
                        Verdict::Approve => Self::try_merge(i, person, &mut out),
                        Verdict::Block { points } if u64::from(*round) < rounds => {
                            Self::send_back(i, *round, points.clone(), false, arbiters, &mut out);
                            Self::step_up(i, failed_again, &mut out);
                            if let Some(agent) = renewed {
                                Self::stop_instead_of_fix(&i.id, agent, &mut out);
                            }
                        }
                        Verdict::Block { .. } => {
                            // An issue in review was taken by a group, so it has one.
                            if let Some(group) = i.group.clone() {
                                i.stage = Stage::Arbitration { round: *round };
                                // One arbiter at a time. One still running, because
                                // a stop failed or an older log left it, is reminded
                                // and stopped like any idle agent, or, once it has
                                // ruled, asked again to stop by `World::missing`. A
                                // fresh one starts once it has ended.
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
            Event::ChecksFinished {
                issue,
                passed,
                failing,
            } => {
                let person = self.person_merges(issue);
                let arbiters = self.stop(issue, &[Role::Arbiter]);
                let round = self.issues.get(issue).map_or(0, |i| i.round);
                let failed_again = self.failed_again(issue, round, "CI failed", false);
                let at = self.applied;
                if let Some(i) = self.issues.get_mut(issue) {
                    match i.stage {
                        Stage::InReview { round } | Stage::Arbitration { round } => {
                            i.checks_ok = Some(*passed);
                            if *passed {
                                Self::try_merge(i, person, &mut out);
                                // Code is reviewed only once CI has passed on it:
                                // the round's reviewer starts now, or the one still
                                // running from the round before hears this round,
                                // or the one judging this round hears what changed
                                // since a commit was pushed during it. One that has
                                // heard it already, as one an older daemon started
                                // at the ready, is left to review.
                                if let Stage::InReview { round } = i.stage
                                    && !i.review_ok
                                    && !i.told
                                {
                                    out.push(Effect::StartReview {
                                        issue: issue.clone(),
                                        round,
                                    });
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
                                // CI failed on a commit pushed during the review:
                                // its author is told, as a fix is, and fixes it
                                // in this review; the reviewer waits for a head
                                // whose checks pass ([`Issue::fixing_in_review`]).
                                if matches!(i.stage, Stage::InReview { .. })
                                    && !i.revised_from.is_empty()
                                {
                                    i.fix.clone_from(&points);
                                    i.told = false;
                                    i.tells_from = at;
                                    out.push(Effect::RequestFix {
                                        issue: issue.clone(),
                                        points,
                                    });
                                    // It counts as a send-back the change earned,
                                    // and steps its author up the ladder as one.
                                    Self::step_up(i, failed_again, &mut out);
                                } else {
                                    i.review_ok = false;
                                    i.settle_approvals(Outcome::SentBack);
                                    Self::send_back(i, round, points, true, arbiters, &mut out);
                                    Self::step_up(i, failed_again, &mut out);
                                }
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
                // A choice is only recorded: the agent that made it carries on,
                // and no stage or agent changes.
                if let DecisionKind::Ruling { approve } = decision.kind {
                    // The arbiter's work is done once its ruling is in; a later
                    // arbitration starts a fresh one, which hears that dispute.
                    let done = self.stop(&decision.issue, &[Role::Arbiter]);
                    let person = self.person_merges(&decision.issue);
                    let round = self.issues.get(&decision.issue).map_or(0, |i| i.round);
                    let failed_again = (!approve)
                        .then(|| self.failed_again(&decision.issue, round, "arbiter ruling", true))
                        .flatten();
                    if let Some(i) = self.issues.get_mut(&decision.issue)
                        && let Stage::Arbitration { round } = i.stage
                    {
                        if approve {
                            out.extend(done);
                            i.review_ok = true;
                            Self::try_merge(i, person, &mut out);
                        } else {
                            let points = vec![decision.reason.clone()];
                            i.settle_approvals(Outcome::SentBack);
                            Self::send_back(i, round, points, false, done, &mut out);
                            Self::step_up(i, failed_again, &mut out);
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
                    // An experiment's outcome overturned: option 0 keeps the
                    // variant, option 1 reverts to the control.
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
                        let reviewers = self.stop(&issue, &[Role::Reviewer]);
                        let arbiters = self.stop(&issue, &[Role::Arbiter]);
                        let person = self.person_merges(&issue);
                        let round = self.issues.get(&issue).map_or(0, |i| i.round);
                        let failed_again = approve
                            .then(|| self.failed_again(&issue, round, "overturned", true))
                            .flatten();
                        if let Some(i) = self.issues.get_mut(&issue) {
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
                // One rule per decision, however often it is overturned.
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
            Event::Merged { issue, repo } => {
                let person = self.person_merges(issue);
                let overturned = self.overturned_on(issue);
                let at = self.applied;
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
                    // An issue from an older log may name repositories it has no
                    // pull request in; only those it has one in merge.
                    if repos
                        .iter()
                        .all(|r| i.merged.contains(r) || !i.pulls.contains_key(r))
                    {
                        // Merged everywhere: the issue is done and closed in its
                        // tracker, and the author, reviewer and arbiter are done.
                        // The folders go to no other author until the author has
                        // ended (`World::in_use`).
                        i.stage = Stage::Done;
                        i.closed_by_loop = true;
                        // The approvals stood and the blocks were merged past.
                        i.settle_approvals(Outcome::Merged);
                        i.settle_blocks(Outcome::Overruled);
                        // Its numbers as they stand now: a later overturn is
                        // not counted, on any issue, so every issue a trial
                        // compares is measured from its start to its merge.
                        i.measured = Some(crate::model::Measured {
                            overturned,
                            rounds: i.rounds(),
                            at,
                        });
                        let folders = i.take_folders();
                        out.push(Effect::Close {
                            issue: issue.clone(),
                        });
                        self.owe_switch_backs(issue, &folders);
                        out.extend(
                            self.stop(issue, &[Role::Author, Role::Reviewer, Role::Arbiter]),
                        );
                        self.release(folders, &mut out);
                        self.settle_rulings_kept(issue);
                    } else {
                        // The next repository's pull request merges after this one's,
                        // and a person merges it when they judge it fit.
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
                    let which = repo
                        .as_ref()
                        .filter(|_| i.pulls.len() > 1)
                        .map_or_else(String::new, |r| format!(" in {r}"));
                    // An older log names no repository: its one pull request's.
                    let branch = repo
                        .as_ref()
                        .or_else(|| i.pulls.keys().next().filter(|_| i.pulls.len() == 1))
                        .and_then(|r| i.branches.get(r))
                        .map_or_else(|| "your own branch".to_string(), Clone::clone);
                    // How to bring the branch up to date is the project's to say,
                    // in its author's brief; without one, a merge and a push,
                    // which no project's rules forbid.
                    let ruled = repo
                        .as_ref()
                        .or_else(|| i.pulls.keys().next())
                        .cloned()
                        .unwrap_or_else(|| issue.project.clone());
                    let has_rules = self.settings.contains_key(&(
                        Scope::Project(ruled.clone()),
                        Some(Role::Author),
                        "brief".into(),
                    ));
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
            Event::PullBranch {
                issue,
                repo,
                number,
                branch,
            } => {
                // Only the branch of the pull request on record: a late read of
                // one since closed or replaced is history.
                if let Some(i) = self.issues.get_mut(issue)
                    && i.pulls.get(repo) == Some(number)
                {
                    i.branches.insert(repo.clone(), branch.clone());
                }
            }
            Event::PullHead {
                issue,
                repo,
                number,
                head,
            } => {
                let person = self.person_merges(issue);
                let first = self
                    .issues
                    .get(issue)
                    .and_then(|i| self.repos_of(i).into_iter().next());
                let at = self.applied;
                // Only the pull request on record: a late read of one since
                // closed or replaced is history.
                if let Some(i) = self.issues.get_mut(issue)
                    && i.pulls.get(repo) == Some(number)
                {
                    let before = i.heads.insert(repo.clone(), head.clone());
                    // A commit pushed during the review, as the author's answer
                    // to a reviewer's point, is judged in the same round: a
                    // revision inside a review is not a new round. CI passes on
                    // the new head before anyone judges it, as at the round's
                    // start ([`Event::ChecksFinished`]), and only then is the
                    // reviewer told what changed, so a verdict before that is
                    // refused. A commit someone else pushed is the same: the
                    // head changed, so it is judged again.
                    let moved = before.as_ref().filter(|b| *b != head);
                    if let (Stage::InReview { .. }, Some(before)) = (i.stage, moved) {
                        Self::revised(i, repo, before, at);
                    }
                    // A commit pushed after the approval, while the daemon
                    // merges: the approval was of the head before it, so it is
                    // taken back in the same round, and the new head is judged
                    // as one pushed during the review. The merge reads the head
                    // first and merges nothing when it is not this one.
                    if let (Stage::Merging, Some(before)) = (i.stage, moved)
                        && !person
                        && !i.merged.contains(repo)
                    {
                        let round = i.round.max(1);
                        i.stage = Stage::InReview { round };
                        i.round = round;
                        Self::revised(i, repo, before, at);
                    }
                    // A commit pushed while a person is to merge does not carry
                    // the approval: the issue goes back to review as a new round.
                    // The head held when it was approved is the one reviewed.
                    // Like any round, its reviewer starts once CI has passed on
                    // the new head ([`Event::ChecksFinished`]).
                    if person && i.stage == Stage::Merging && before.is_some_and(|b| b != *head) {
                        let round = i.round.max(1).saturating_add(1);
                        i.stage = Stage::InReview { round };
                        i.round = round;
                        i.review_ok = false;
                        i.review_waived = false;
                        i.checks_ok = None;
                        i.told = false;
                        i.revised_from.clear();
                        i.set_checks(CheckState::Running);
                        // No ready check reads the change for this round, so
                        // its removed and skipped tests are not listed; the
                        // bug test runs at the first repository's head, from
                        // the merge base the runner finds.
                        i.tests = Some(TestReport {
                            round,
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
                }
            }
            Event::PullClosed {
                issue,
                repo,
                number,
            } => {
                let repos = self
                    .issues
                    .get(issue)
                    .map(|i| self.repos_of(i))
                    .unwrap_or_default();
                // A running reviewer or arbiter was judging the closed one: a
                // fresh one starts once ready names its replacement. One stopped
                // now ends while the issue is fixed, so it does not count against
                // `starts`.
                let reviewers = self.stop(issue, &[Role::Reviewer]);
                let arbiters = self.stop(issue, &[Role::Arbiter]);
                if let Some(i) = self.issues.get_mut(issue)
                    && i.pulls.get(repo) == Some(number)
                    && let Some(round) = match i.stage {
                        Stage::InReview { round }
                        | Stage::Arbitration { round }
                        | Stage::Fixing { round } => Some(round),
                        Stage::Merging => Some(i.round.max(1)),
                        _ => None,
                    }
                {
                    // Dropped, so that ready asks for the number of the one the
                    // author reopens or opens in its place.
                    i.pulls.remove(repo);
                    i.merged.remove(repo);
                    let branch = i.branches.remove(repo);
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
                    // It cannot be reopened once its branch is deleted, as when the
                    // code host closed it for that reason.
                    let point = format!(
                        "{before}pull request {number}{which} was closed without merging: reopen \
                         it if its branch still exists, or open a new one{there}"
                    );
                    i.review_ok = false;
                    // Even a reopen is reviewed: the closed branch can take new
                    // commits, and the record does not say which ones a person
                    // approved.
                    i.review_waived = false;
                    out.extend(reviewers);
                    if matches!(i.stage, Stage::Fixing { .. }) {
                        // Already back with its author, as after a failed check: one
                        // more point, in the same stage and round.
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
                self.links_made.insert((issue.clone(), on.clone()), *at_ms);
            }
            Event::IssueFiled {
                group,
                agent,
                issue,
                ..
            } => {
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
            Event::Held => self.held = true,
            Event::WriteAsked { id, repo, write } => {
                self.writes
                    .entry(id.clone())
                    .or_insert_with(|| crate::write::WriteRecord {
                        repo: repo.clone(),
                        write: write.clone(),
                        progress: crate::write::Progress::Pending,
                        asked_ms: 0,
                        finished_ms: None,
                    });
            }
            Event::WriteDone { id, done, .. } => {
                if let Some(w) = self.writes.get_mut(id) {
                    w.progress = crate::write::Progress::Done { done: done.clone() };
                }
            }
            Event::WriteFailed {
                id,
                kind,
                why,
                status,
                ..
            } => {
                if let Some(w) = self.writes.get_mut(id) {
                    w.progress = crate::write::Progress::Failed {
                        kind: kind.clone(),
                        why: why.clone(),
                        status: *status,
                    };
                }
            }
            Event::Moved { issue, stage } => self.apply_move(issue, *stage, &mut out),
            Event::Resumed => {
                self.held = false;
                self.held_since = None;
            }
            // A report for a project no longer configured comes too late to matter.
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
                    // Its issue starts no agent until a person starts it again;
                    // an investigator works on no issue, and its investigation
                    // ends with its session.
                    if let Some(issue) = &a.issue {
                        self.stopped_issues
                            .entry(issue.clone())
                            .or_insert_with(|| agent.clone());
                    }
                    out.extend(self.stop_agent(agent));
                    self.person_stops.insert(agent.clone(), None);
                }
            }
            Event::IssueStartedByPerson { issue } => {
                self.stopped_issues.remove(issue);
            }
            // Lowering a machine's slots stops nothing: no slot is given out
            // there until enough are given back.
            Event::MachineSet { machine, slots } => match slots {
                Some(n) => {
                    self.slots.insert(machine.clone(), *n);
                }
                None => {
                    self.slots.remove(machine);
                }
            },
            // Older logs hold these, from when temet-work deployed what merged.
            Event::Retried { .. } | Event::Deployed { .. } | Event::Verified { .. } => {}
        }
        self.record_probe_start(event);
        // The event may have moved an issue to a stage that builds elsewhere,
        // or ended a step that held a slot: what it starts is judged on the
        // slots as they are after it.
        self.settle_slots();
        out.retain(|e| {
            !self.waits_for_scope(e)
                && !self.waits_for_person(e)
                && !self.waits_for_unassigned(e)
                && !self.waits_for_disk(e)
                && !self.waits_for_slot(e)
                && !self.waits_for_bug_test(e)
        });
        let mut out = self.retarget(out);
        // The account of a start is that of the group the stage runs in, which
        // `retarget` has put in the start.
        out.retain(|e| !self.waits_for_limit(e) && !self.waits_for_outage(e));
        self.follow_scope();
        out.extend(self.drop_left());
        // A switch back is asked for at once in the batch the folder's last
        // agent ends in, or in the one that owes it when none runs.
        let due = self.switch_backs_due();
        out.extend(
            due.difference(&due_before)
                .filter_map(|f| self.folders.get(f))
                .map(Self::switch_back),
        );
        // An issue is taken or placed whatever the disks and usage limits
        // hold: the disks are not in the log, and a replay must place it
        // alike; only the start on a machine short of disk, or on an account
        // whose limit has not reset, waits, and `missing` asks for it again.
        // The fixes and review rounds waiting for a build slot take a free one
        // before a new author does; a placed author holds its slot already.
        self.settle_slots();
        let placed = self.place();
        out.extend(placed.into_iter().filter(|e| {
            !self.waits_for_disk(e) && !self.waits_for_limit(e) && !self.waits_for_outage(e)
        }));
        out
    }

    /// Takes out what the configuration no longer lists once nothing holds it:
    /// a leaving folder once no issue holds it and no agent that held it runs
    /// ([`World::in_use`]), except a worktree, whose removal it asks for then
    /// and which stays, leaving, until that is reported done
    /// ([`Event::WorktreeRemoved`]) or given up ([`Event::WorktreeLeft`]), or its
    /// project has left the configuration; a leaving group once none of its issues is in the
    /// loop, none of its agents runs and its investigation has ended; a leaving
    /// project once none of its issues is refining or past ready, with its new
    /// and ready issues, which nothing would take, its milestones and the
    /// settings the file gave it and its milestones; it is kept in
    /// [`World::gone`]. It depends on the events alone, so a replay takes out
    /// the same.
    fn drop_left(&mut self) -> Vec<Effect> {
        let leaving = self.folders.values().any(|f| f.leaving)
            || self.groups.values().any(|g| g.leaving)
            || self.projects.values().any(|p| p.leaving);
        if !leaving {
            return Vec::new();
        }
        let in_use: BTreeSet<FolderId> = self.in_use().into_iter().cloned().collect();
        // A worktree that goes is removed from its checkout, and stays until
        // that is done, so a removal that fails or is lost to a restart is asked
        // for again ([`World::missing`]); a hand-made clone and a main folder
        // are the person's, stay on disk, and go at once.
        let readers_kept: BTreeSet<FolderId> = self
            .folders
            .values()
            .filter(|f| {
                f.leaving
                    && self.checkout_on(&f.project, &f.machine).is_none()
                    && self.readers_folder_in_use(&f.project, &f.machine, None)
            })
            .map(|f| f.id.clone())
            .collect();
        let mut out = Vec::new();
        let mut gone = Vec::new();
        let mut freed: BTreeMap<(ProjectId, MachineId), String> = BTreeMap::new();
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
                freed.insert((f.project.clone(), f.machine.clone()), c);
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
        for ((project, machine), checkout) in freed {
            if self.checkout_on(&project, &machine).is_some() {
                continue;
            }
            if let Some(path) = self.readers_folder(&project) {
                out.push(Effect::RemoveReaders {
                    project,
                    machine,
                    checkout,
                    path: path.to_string_lossy().into_owned(),
                });
            }
        }
        // A removal is not asked for again once the configuration no longer
        // lists the worktree's project: it was asked for once, as it became
        // free, and whatever that left on disk is the person's. The folder
        // goes; listed again, it is made anew. (One whose machine has left
        // the configuration goes when the runner part gives it up,
        // [`Event::WorktreeLeft`]: the configuration names machines only
        // through their folders, which it removes before it adds the new ones.)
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
                !self.issues.values().any(|i| {
                    i.id.project == p.id
                        && !matches!(i.stage, Stage::New | Stage::Ready | Stage::Done)
                })
            })
            .map(|p| p.id.clone())
            .collect();
        for p in gone {
            if let Some(left) = self.projects.remove(&p) {
                self.gone.insert(p.clone(), left);
            }
            // The file's settings for it were kept while its work finished
            // (`Config::events`); a person's stay for when it is listed again.
            self.settings.retain(|(scope, _, _), e| {
                e.by != FILE
                    || !matches!(scope, Scope::Project(id) | Scope::Milestone { of: id, .. } if *id == p)
            });
            self.milestones.remove(&p);
            self.channels.remove(&p);
            self.issues
                .retain(|id, i| id.project != p || i.stage == Stage::Done);
            self.stopped_issues
                .retain(|id, _| id.project != p || self.issues.contains_key(id));
            self.project_files.remove(&p);
        }
        out.retain(|_| true);
        out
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
    /// folder order: the one asked for may have failed, as on a machine that
    /// cannot be reached, or been lost to a restart, since a replay drops
    /// effects. It is asked for while the daemon is held too: it starts no work.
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
    /// ([`Self::switch_backs_due`]), in folder order: the one asked for may have
    /// failed or been lost to a restart. It is asked for while the daemon is
    /// held too: it starts no work.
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
        // The sort keeps the order of those that come after.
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
                        branch: issue.branches.get(r).cloned(),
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

    /// Whether `agent`'s issue is waiting on it to finish its step: a refiner while
    /// its issue is refining, an author while it is worked on, a reviewer that has
    /// heard its round, an arbiter while the issue is with the arbiter. Once a
    /// reviewer's or arbiter's approval is in, the issue waits on the checks, not
    /// on that agent. An arbiter that has ruled on the issue has finished its step,
    /// and so has an author on a paused issue that has not heard its fixes. A
    /// group's investigation waits on its investigator until it says it is done.
    /// Nothing waits on an agent whose step is over for good
    /// ([`Self::over_for_good`]), such as an old author whose issue works again
    /// in another folder: it is not reminded, and its stop is asked for again.
    /// While the daemon is held ([`World::held`]), nothing waits on an
    /// investigator or on an agent of a paused issue. Nothing waits on an agent a
    /// person stopped ([`World::person_stops`]): it did not give up its step.
    /// Nor on an agent a person took off its issue.
    pub fn waiting_on(&self, agent: &Agent) -> bool {
        if self.person_stops.contains_key(&agent.id) {
            return false;
        }
        if agent.unassigned {
            return false;
        }
        // A held daemon pushes no agent of a paused issue, nor an investigator:
        // one at work finishes its turn, and none is reminded into another or
        // stopped for sitting idle, since a person may be talking to it in its
        // terminal. An issue with a pull request merged is not paused, and its
        // agents are waited on as ever, so its arbiter is not stopped mid-ruling.
        if self.held
            && agent
                .issue
                .as_ref()
                .and_then(|id| self.issues.get(id))
                .is_none_or(|i| self.paused(i))
        {
            return false;
        }
        if self.investigates(agent) {
            return true;
        }
        let Some(i) = agent.issue.as_ref().and_then(|id| self.issues.get(id)) else {
            return false;
        };
        if self.over_for_good(agent) {
            return false;
        }
        // Its issue waits for a build slot: the wait is not the agent's.
        if self.slot_short(i).is_some() {
            return false;
        }
        match (i.stage, agent.role) {
            (Stage::Refining, Role::Refiner) | (Stage::Working, Role::Author) => true,
            (Stage::Fixing { .. }, Role::Author) => i.told || !self.paused(i),
            // CI failed on a commit pushed during the review: its author fixes
            // that in the review.
            (Stage::InReview { .. }, Role::Author) if i.fixing_in_review() => {
                i.told || !self.paused(i)
            }
            (Stage::Arbitration { .. }, Role::Arbiter) => {
                !i.review_ok
                    && !self.decisions.values().any(|d| {
                        d.issue == i.id
                            && d.by == agent.id
                            && matches!(d.kind, DecisionKind::Ruling { .. })
                    })
            }
            // While CI runs on a commit pushed during the review, the reviewer
            // has not been told of it yet, and while its author fixes what CI
            // found there the stage needs the author: in neither is the reviewer
            // waited on, reminded or stopped.
            (Stage::InReview { .. }, Role::Reviewer) => {
                i.to_tell() == Some(Role::Reviewer) && i.told && !i.review_ok
            }
            _ => false,
        }
    }

    /// The agent of `role` working on `issue` whose session has not ended; the
    /// one started last when there are several. One started before a person
    /// moved the issue ([`Self::before_move`]) is not working on it, though it
    /// may still run while its stop fails: a fresh one takes its place and
    /// hears what the issue's stage needs. One a person took off the issue
    /// no longer works on it ([`World::stopping`]).
    pub fn running(&self, issue: &IssueId, role: Role) -> Option<&Agent> {
        self.agents
            .values()
            .filter(|a| a.role == role && a.works_on(issue) && !self.before_move(a))
            .max_by_key(|a| a.started)
    }

    /// The agents each issue needs now and does not have: a refiner while it is
    /// refining, an author while it is worked on, a reviewer in review once CI
    /// has passed on the round's change, an arbiter with the arbiter. An issue in
    /// review whose CI has not passed needs no reviewer yet, and a reviewer still
    /// running from the round before is not told of the round until it has. An
    /// issue in review or with the arbiter whose approval is in needs neither
    /// while its checks run. This brings back an agent whose session
    /// ended, or one the daemon decided on and did not start before it stopped. A
    /// running author or reviewer that has not heard its fixes or its round is
    /// told again, and an arbiter that ruled in an earlier arbitration and still
    /// runs is asked again to stop. So is every agent that runs although its step
    /// is over for good ([`Self::over_for_good`]), first, since its stop may have
    /// failed or been lost to a restart; then each worktree removal not yet
    /// reported done ([`Self::removals_again`]) and each switch back owed that
    /// may run ([`Self::switch_backs_again`]). After the `starts` setting's number of agents of one role have
    /// ended while one issue waited on them it gives up, and says so. Agents whose programs were
    /// lost do not count toward `starts`; after [`LOST_PER_START`] times `starts` of them it gives
    /// up too, with a line of its own. A paused
    /// issue gets nothing until it is back in its group's scope and the daemon is
    /// not held, and then what its stage needs. A running investigation whose
    /// investigator never started gets one, once the daemon is not held. An
    /// issue a person stopped an agent of ([`World::stopped_by`]) gets no agent
    /// until a person starts it again, and its merge as ever;
    /// an agent a person stopped is told nothing, and its stop is asked for
    /// again until it ends.
    pub fn missing(&self) -> Missing {
        let mut out = self.missing_without_outages();
        out.start.retain(|e| !self.waits_for_outage(e));
        out
    }

    pub(crate) fn missing_without_outages(&self) -> Missing {
        let mut out = Missing {
            start: self.stops_again(),
            ..Missing::default()
        };
        out.start.extend(self.removals_again());
        out.start.extend(self.switch_backs_again());
        out.start.extend(self.briefs_again());
        out.start.extend(self.deliveries_again());
        out.start.extend(self.missing_investigators());
        for i in self.issues.values().filter(|i| !self.paused(i)) {
            // A bug test lost to a restart or a failure is asked for again
            // while its round waits on it; the runner part runs one at a time.
            if let Some(round) = self.bug_test_due(i)
                && !self.stopped_issues.contains_key(&i.id)
            {
                out.start.push(Effect::RunBugTest {
                    issue: i.id.clone(),
                    round,
                });
            }
            // A merge lost to a restart or a failure is asked for again; the
            // code-host part does not repeat a merge already done or running.
            let id = i.id.clone();
            let finishing = match i.stage {
                Stage::Merging if self.person_merges(&id) => {
                    // A person merges it: nothing to ask for.
                    continue;
                }
                Stage::Merging => Some(Effect::Merge { issue: id }),
                _ => None,
            };
            if let Some(effect) = finishing {
                out.start.push(effect);
                continue;
            }
            let Some(group) = i.group.clone() else {
                continue;
            };
            let (role, effect) = match i.stage {
                Stage::Refining => (
                    Role::Refiner,
                    Effect::StartAgent {
                        group,
                        role: Role::Refiner,
                        issue: i.id.clone(),
                        folder: None,
                    },
                ),
                // Worked on, fixed, or fixing in review what CI found on a commit
                // pushed during the review.
                _ if matches!(i.stage, Stage::Working | Stage::Fixing { .. })
                    || i.fixing_in_review() =>
                {
                    // A folder not yet prepared for the issue is prepared first;
                    // its author starts once it is ([`Event::FolderPrepared`]).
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
                // Approved, by a verdict, a ruling or a person's overturn: only the
                // checks are left.
                Stage::InReview { .. } | Stage::Arbitration { .. } if i.review_ok => continue,
                // Code is reviewed only once CI has passed on it: until then no
                // reviewer starts, and one still running from the round before
                // is not told of this one.
                Stage::InReview { .. } if i.checks_ok != Some(true) => continue,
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
                // An arbiter whose ruling is in has finished its step, so nothing
                // reminds or stops it. One still running when the issue waits on an
                // arbiter again is one whose stop failed, or that an older log left
                // running: ask for its stop again, and a fresh one starts once it
                // has ended.
                if role == Role::Arbiter {
                    out.start.extend(
                        self.agents
                            .values()
                            .filter(|a| {
                                a.role == Role::Arbiter
                                    && a.works_on(&i.id)
                                    // One started to hear a message has not
                                    // heard this dispute.
                                    && (a.called || !self.waiting_on(a))
                                    // Asked for with every agent a person stopped.
                                    && !self.person_stops.contains_key(&a.id)
                            })
                            .map(|a| Effect::StopAgent {
                                agent: a.id.clone(),
                            }),
                    );
                }
                // Running, but not yet told what its stage needs: say it again.
                // The part that delivers it drops a message already waiting. One
                // a person moved hears it in the brief it is sent
                // ([`Self::briefs_again`]).
                // One that runs what a step up the ladder replaced is being
                // stopped: a fresh one starts once it has ended.
                if !i.told && !working.awaits_brief() && !self.replaced(working) {
                    match (i.to_tell(), i.stage) {
                        (Some(Role::Author), _) => out.start.push(Effect::RequestFix {
                            issue: i.id.clone(),
                            points: i.fix.clone(),
                        }),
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
            // A person stopped an agent of it: none starts until the person says so.
            if self.stopped_issues.contains_key(&i.id) {
                continue;
            }
            // One a person took off the issue still runs: a fresh one starts once
            // it has ended, so two sessions never do one step.
            if self.stopping(&i.id, role) {
                continue;
            }
            // Only agents that ended while the issue waited on them count: not one
            // the loop stopped because the issue went back to its author. One
            // whose program was lost, as to a reboot, counts toward a limit of
            // its own, so a program lost at the same point every run is not
            // started forever. Those started before a person moved the issue or
            // sent it to a refiner worked on what that replaced, and count no more.
            let of_role: Vec<&Agent> = self
                .agents
                .values()
                .filter(|a| {
                    a.issue.as_ref() == Some(&i.id) && a.role == role && !self.before_move(a)
                })
                .collect();
            let tried = of_role.iter().filter(|a| a.ended_waited_on).count();
            let lost = of_role.iter().filter(|a| a.lost_waited_on).count();
            let starts = self.setting_number(&i.id, Some(role), "starts");
            if tried as u64 >= starts {
                out.given_up.push(format!(
                    "{}: {tried} {}s ended before it moved on; no more are started",
                    i.id,
                    role.name()
                ));
            } else if lost as u64 >= starts.saturating_mul(LOST_PER_START) {
                out.given_up.push(format!(
                    "{}: the programs of {lost} {}s were lost before it moved on; no more are started",
                    i.id,
                    role.name()
                ));
            } else {
                out.start.push(effect);
            }
        }
        out.start.retain(|e| {
            !self.waits_for_person(e)
                && !self.waits_for_unassigned(e)
                && !self.waits_for_disk(e)
                && !self.waits_for_slot(e)
                && !self.waits_for_bug_test(e)
        });
        out.start = self.retarget(std::mem::take(&mut out.start));
        // After `retarget`, so a start's account is that of the group the stage
        // runs in.
        out.start.retain(|e| !self.waits_for_limit(e));
        out
    }

    /// A stop for each agent that runs although its step is over for good
    /// ([`Self::over_for_good`]), or that a person stopped, in agent order. The
    /// loop asked for it when the step ended or the person asked, but that stop
    /// may have failed, or been lost to a restart, since a replay drops effects.
    /// It is asked for on a paused issue too: a stop starts no work.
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
    /// agent of, or tell something to an agent a person stopped. The loop drops
    /// it. A review round starts a reviewer when none runs, else tells the one
    /// that runs; a fix goes to the running author. [`World::missing`] asks again
    /// once the issue is started and the stopped agent has ended.
    fn waits_for_person(&self, effect: &Effect) -> bool {
        let stopped = |issue: &IssueId, role: Role| match self.running(issue, role) {
            Some(a) => self.person_stops.contains_key(&a.id),
            None => self.stopped_issues.contains_key(issue),
        };
        match effect {
            Effect::StartAgent { issue, .. } => self.stopped_issues.contains_key(issue),
            Effect::StartReview { issue, .. } => stopped(issue, Role::Reviewer),
            Effect::Tell { agent, .. } => self.person_stops.contains_key(agent),
            Effect::RequestFix { issue, .. } => self
                .running(issue, Role::Author)
                .is_some_and(|a| self.person_stops.contains_key(&a.id)),
            _ => false,
        }
    }

    /// Whether nothing will need `agent` again: an agent on an issue that is
    /// done, or back to new or ready, as after a reopen in the tracker or a
    /// person's move; one started before a
    /// person last moved its issue, at any stage the issue has reached since;
    /// any but the refiner on an issue being refined; a refiner whose issue's
    /// plan is in; an author whose issue holds other folders than the ones it
    /// held; an investigator whose investigation has ended. An author or
    /// reviewer on an issue in review, being fixed or merging, a refiner while
    /// its issue is refining and the investigator of a running investigation
    /// are still needed. An arbiter that has ruled is asked to stop by
    /// [`Self::missing`] once its issue waits on an arbiter again.
    pub fn over_for_good(&self, agent: &Agent) -> bool {
        // A person took it off its issue: its stop is asked for until it ends.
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
        if self.before_move(agent) {
            return true;
        }
        // Started to hear a message: done once its turn on it has ended and
        // nothing waits for it, unless its stage has come to need it.
        if agent.called && i.stage != Stage::Done && !self.needs(i, agent.role) {
            return self.call_over(agent);
        }
        match i.stage {
            // Back to new or ready, every agent on it is from before: a reopen
            // in the tracker or a person's move ended their steps.
            Stage::Done | Stage::New | Stage::Ready => true,
            Stage::Refining => agent.role != Role::Refiner,
            _ => match agent.role {
                Role::Refiner => i.plan.is_some(),
                // Its issue let them go, as at a close before a reopen, and
                // holds others now, for a later author.
                // Or a later step up the escalation ladder replaced what it runs,
                // or a review round went to a fresh author instead of it.
                Role::Author => {
                    let holds =
                        |f: &FolderId| i.folder.as_ref() == Some(f) || i.other_folders.contains(f);
                    (i.folder.is_some() && !agent.held.is_empty() && !agent.held.iter().any(holds))
                        || self.replaced(agent)
                }
                _ => false,
            },
        }
    }

    /// The folder `agent` runs in: the work folder it was started in, else, for
    /// a reader, its readers' folder, made on the agent's machine.
    pub fn folder_of(&self, agent: &Agent) -> Option<std::path::PathBuf> {
        if let Some(f) = agent.folder.as_ref().and_then(|f| self.folders.get(f)) {
            return Some(std::path::PathBuf::from(&f.path));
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

    /// What starting an agent takes: its id, the machine and folder it runs in,
    /// and its brief. The id is its role and a number, counting every agent of
    /// that role this world has started (`author-3`). An author runs in the work
    /// folder it holds; a refiner, reviewer or arbiter runs in the readers'
    /// folder of the issue's project on its `machine`, and never waits for a work
    /// folder. `None` when the issue is unknown. An investigator works for its
    /// group, not on an issue: it starts through [`World::launch_investigator`].
    pub fn launch(
        &self,
        group: &GroupId,
        role: Role,
        issue: &IssueId,
        folder: Option<&FolderId>,
    ) -> Option<Launch> {
        if role == Role::Investigator {
            return None;
        }
        let i = self.issues.get(issue)?;
        // Counted, since a store loads only running agents: the ended ones
        // still hold their numbers.
        let held = self.agents.values().filter(|a| a.role == role).count() as u64;
        let n = held.max(self.counters.agents.get(&role).copied().unwrap_or(0)) + 1;
        let (machine, path) = match folder.and_then(|f| self.folders.get(f)) {
            Some(f) => (f.machine.clone(), Some(std::path::PathBuf::from(&f.path))),
            // An author runs only in the folders it holds.
            None if role == Role::Author => (MachineId::new(LOCAL), None),
            None => self.reader_place(i, role),
        };
        let reads = if folder.is_none() && role != Role::Author {
            self.reader_reads(i, role)
        } else {
            crate::placement::ReadersFolder::Empty
        };
        // An author holding folders in several repositories is told each one.
        let held: Vec<brief::Held> = if role == Role::Author {
            i.folder
                .iter()
                .chain(&i.other_folders)
                .filter_map(|id| self.folders.get(id))
                .map(|f| brief::Held {
                    project: f.project.clone(),
                    repo: self
                        .projects
                        .get(&f.project)
                        .map_or_else(String::new, |p| p.repo.clone()),
                    path: f.path.clone(),
                })
                .collect()
        } else {
            Vec::new()
        };
        let chosen = self.chosen(group, role, Some(issue));
        let resume = self.start_resume(issue, role, &machine, folder, &chosen);
        // A resumed session's files are in the lost agent's account folder,
        // so it carries on under that account, limited or not.
        let account = match &resume {
            Some(r) => self.agents.get(&r.from).and_then(|a| a.account.clone()),
            None => self.start_account(&Scope::Task(issue.clone()), role, &chosen, &machine),
        };
        // The variant is the one the setting names now, which a resume checked
        // is the one the lost agent ran.
        let variant = self.variant_of(&Scope::Task(issue.clone()), role);
        let agent = self.agent_id(role, n);
        let variant_folder = self.variant_folder_of(variant.as_ref(), &agent);
        let passages = variant
            .as_ref()
            .map(crate::variants::Variant::passages)
            .unwrap_or_default();
        Some(Launch {
            agent,
            group: group.clone(),
            machine,
            folder: folder.cloned(),
            resume,
            account,
            variant,
            variant_folder,
            brief: {
                crate::launch::Brief {
                    runtime: chosen.runtime,
                    model: chosen.model,
                    effort: chosen.effort,
                    permission: self
                        .setting_text(issue, Some(role), "permission")
                        .unwrap_or_default(),
                    compact_at: self.setting_count(issue, Some(role), "compact_at"),
                    subagent_model: self.setting_text(issue, Some(role), "subagent_model"),
                    ..brief::write(
                        role,
                        i,
                        self.source_name(issue),
                        &self.area_repos(issue),
                        brief::Workplace {
                            folder: path,
                            shared: false,
                            reads,
                            held,
                            notes: self.brief_notes_on(issue, &self.repos_of(i), role),
                            issue_notes: self
                                .brief_notes_for(issue, role)
                                .into_iter()
                                .cloned()
                                .collect(),
                            passages,
                        },
                        &self.pulled(i),
                        &self.rules_for(issue, group),
                    )
                }
            },
        })
    }

    /// The session the next agent of `role` on `issue` is to carry on: the
    /// session of the role's last agent, resumed to hear the messages waiting
    /// for the role ([`Self::call_resume`]), else the one [`Self::resume_of`]
    /// takes.
    pub fn start_resume(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
    ) -> Option<crate::launch::Resume> {
        self.call_resume(issue, role, machine, folder)
            .or_else(|| self.resume_of(issue, role, machine, folder, chosen))
    }

    /// The session the next agent of `role` on `issue` is to carry on: that of
    /// the last agent of the role on it, when that agent's program was lost
    /// while the issue waited on it and its session id is known. When a fix
    /// needs an author or a review round a reviewer, the last one is taken
    /// back too when it ended for any other reason than these: a person
    /// stopped it, took it off the issue or moved the issue, the runner part
    /// stopped it after its last reminder, or its context was renewed
    /// ([`crate::Event::AuthorRenewed`]). The new agent
    /// must run where it ran (`machine`, and the work folder `folder`, none for
    /// a reader) with the runtime and model `chosen` now, so a person's change
    /// of model starts it fresh. An agent whose terminal never ran is passed
    /// over, unless it was itself a resume, which then failed: the next start is
    /// fresh. So is the next start after an agent that resumed a session and
    /// ended again within [`RESUME_LOST_WITHIN_MS`] of its own start, or when
    /// either time is not known. Agents started before a person moved the issue
    /// worked on what that replaced, and are not resumed. The resumed session
    /// first hears what a running agent of the role would hear now: the fixes,
    /// or the next round; else that its session was started again.
    pub fn resume_of(
        &self,
        issue: &IssueId,
        role: Role,
        machine: &MachineId,
        folder: Option<&FolderId>,
        chosen: &crate::stages::Chosen,
    ) -> Option<crate::launch::Resume> {
        let mut of_role: Vec<&Agent> = self
            .agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(issue) && a.role == role)
            .collect();
        of_role.sort_by_key(|a| a.started);
        let last = of_role
            .into_iter()
            .rev()
            .find(|a| !a.not_started || a.resumed_from.is_some())?;
        if last.not_started
            || last.unassigned
            || self.before_move(last)
            || self.person_stops.contains_key(&last.id)
            || last.stopped_idle
            || self.renewed_past(last)
        {
            return None;
        }
        let i = self.issues.get(issue)?;
        // The agent the stage needs told: an author what to fix, while fixed
        // or fixing in review; a reviewer the round, or what changed in it.
        let round = match (i.to_tell(), i.stage) {
            (Some(Role::Author), _) if role == Role::Author => Some(None),
            (Some(Role::Reviewer), Stage::InReview { round }) if role == Role::Reviewer => {
                Some(Some(round))
            }
            _ => None,
        };
        let ended_between = round.is_some()
            && last.state == AgentState::Ended
            && !self.person_stops.contains_key(&last.id)
            && !last.stopped_idle
            && !self.renewed_past(last);
        if !last.lost_waited_on && !ended_between {
            return None;
        }
        // An agent a person moved here must have had this issue's brief.
        if last.moved_from.is_some() && !last.briefed {
            return None;
        }
        let session_id = last.session_id.clone()?;
        let same_runtime = chosen.runtime.is_none() || chosen.runtime == last.runtime;
        if !same_runtime
            || chosen.model != last.model
            || &last.machine != machine
            || last.folder.as_ref() != folder
        {
            return None;
        }
        // A session never carries on under a different corpus: a variant
        // that changed, in its id or any piece's digest, starts fresh.
        let scope = Scope::Task(issue.clone());
        if !Self::same_variant(
            last.variant.as_ref(),
            self.variant_of(&scope, role).as_ref(),
        ) {
            return None;
        }
        if last.resumed_from.is_some() {
            let started = self.activity.started_ms(&last.id)?;
            let ended = self.activity.since_ms(&last.id)?;
            if ended.saturating_sub(started) < RESUME_LOST_WITHIN_MS {
                return None;
            }
        }
        let heard = || -> Vec<crate::model::Note> {
            self.notes_since(&last.id).into_iter().cloned().collect()
        };
        let message = match round {
            // The fixes, or the round, as a running agent would hear them.
            Some(None) if !i.told => brief::fixes_hearing(i, &self.repos_of(i), &i.fix, &heard()),
            Some(Some(n)) if !i.told => brief::review_hearing(
                i,
                n,
                &self.pulled(i),
                &self.brief_notes_on(&i.id, &self.repos_of(i), Role::Reviewer),
                &heard(),
                &self.readers_folder_on(&self.folders_of(i), machine),
            ),
            _ if last.lost_waited_on => brief::resume_message(role, issue, &last.id),
            _ => brief::resume_after_end(role, issue, &last.id),
        };
        Some(crate::launch::Resume {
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
    fn stop(&self, issue: &IssueId, roles: &[Role]) -> Vec<Effect> {
        self.agents
            .values()
            .filter(|a| {
                a.issue.as_ref() == Some(issue)
                    && roles.contains(&a.role)
                    && a.state != AgentState::Ended
            })
            .map(|a| Effect::StopAgent {
                agent: a.id.clone(),
            })
            .collect()
    }

    /// Sends an issue back to its author with what to fix, and stops its running
    /// arbiters (`arbiters`, from [`Self::stop`]). An arbiter's work ends with its
    /// ruling, and its brief names the round and pull requests it was started for,
    /// so the next final-round block starts a fresh one.
    fn send_back(
        i: &mut Issue,
        round: u8,
        points: Vec<String>,
        keeps_round: bool,
        arbiters: Vec<Effect>,
        out: &mut Vec<Effect>,
    ) {
        out.extend(arbiters);
        i.checks_wait();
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
            // Approved, now to be fixed: back to the author, with the person's reason.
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
            // Sent back, now to merge: the fix finishes, then the checks decide.
            match i.stage {
                Stage::Fixing { .. } => i.review_waived = true,
                Stage::InReview { .. } => {
                    out.extend(reviewers);
                    i.review_waived = true;
                    i.review_ok = true;
                    // The stopped reviewer judges no check, and no one else
                    // will: as with a send-back, the running ones wait.
                    i.checks_wait();
                    Self::try_merge(i, person, out);
                }
                _ => {}
            }
        }
        false
    }

    /// What a send-back the change earned leads to, before it is applied: the
    /// step its author takes up the escalation ladder ([`World::escalation`]),
    /// with the author running now, which runs what the step replaces. None
    /// when no step is due.
    fn failed_again(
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

    /// Counts a send-back the change earned, after [`Self::send_back`], and
    /// takes the step up the ladder that was due ([`Self::failed_again`]). A
    /// running author cannot change what it runs, so it is stopped instead of
    /// told the fix: a fresh one starts as the step says once it has ended,
    /// and hears the fix in its brief.
    fn step_up(i: &mut Issue, step: Option<(Escalation, Option<AgentId>)>, out: &mut [Effect]) {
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

    /// What a reviewer's verdict on round `round` of `i` says beside approve or
    /// block, from a verdict line that gives it: each of the plan's checks is
    /// failed when `failed` names it and passed otherwise, and each point of the
    /// round before stays open when `open` names it and is resolved otherwise.
    /// Unlike a ready, such a line marks a check from an older plan too, since
    /// it names every check.
    fn judge(i: &mut Issue, round: u8, failed: Option<&[usize]>, open: Option<&[usize]>) {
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
            && i.round_before(round).is_some()
            && let Some(before) = i.reviews.last_mut()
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
    fn try_merge(issue: &mut Issue, person: bool, out: &mut Vec<Effect>) {
        if issue.review_ok && issue.checks_ok == Some(true) {
            issue.stage = Stage::Merging;
            if !person {
                out.push(Effect::Merge {
                    issue: issue.id.clone(),
                });
            }
        }
    }

    /// A commit pushed to `repo`'s pull request while `i` is in review moved
    /// its head on from `before`, at `at` events applied. The round stays and
    /// waits for CI on the new head; the fixes CI asked for on an older head are
    /// moot. A reviewer that had heard of the round, or of an earlier such
    /// commit whose checks are still to pass, judges what changed since the
    /// head it heard of ([`Issue::revised_from`]); one that had not hears of the
    /// round itself. A person's overturn that waived the review stands.
    fn revised(i: &mut Issue, repo: &ProjectId, before: &str, at: u64) {
        if i.told || !i.revised_from.is_empty() {
            i.revised_from
                .entry(repo.clone())
                .or_insert_with(|| before.to_string());
        }
        i.checks_ok = None;
        i.told = false;
        i.tells_from = at;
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
    /// `folders` that was prepared for `issue`, which has finished and lets them
    /// go, so the next author can start there: the one step temet-work takes in
    /// a person's own checkout. A main folder `issue` held but never had
    /// prepared is the person's as it was: no author of `issue` ran there. The
    /// switch back is asked for once no agent that held the folder runs, so it
    /// never switches the branch under a running author
    /// ([`Self::switch_backs_due`]). The part that does it leaves a folder with
    /// anything uncommitted alone and says why. Call it before
    /// [`Self::release`], which forgets what a folder was prepared for.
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
    /// tracker's order, then the key.
    pub(crate) fn rank(group: &Group, issue: &Issue) -> (usize, u64, String) {
        let milestone = issue
            .milestone
            .as_ref()
            .and_then(|m| group.milestones.iter().position(|g| g == m))
            .unwrap_or(usize::MAX);
        (milestone, issue.order, issue.id.key.clone())
    }

    /// Whether `issue` has left the scope of the group that took it: the group no
    /// longer lists its milestone, its project or its area. It is worked out each
    /// time from the issue and the group, so nothing about it is stored. A done
    /// issue has not left.
    /// An issue of a project the configuration no longer lists has not left:
    /// it finishes in the group that took it.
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
    /// merged. One with a pull request merged is past the agents and finishes,
    /// and a done one has nothing left to start.
    pub fn paused(&self, issue: &Issue) -> bool {
        (self.held || self.out_of_scope(issue))
            && issue.merged.is_empty()
            && issue.stage != Stage::Done
    }

    /// Whether `effect` starts or tells an agent, or asks for a merge, on a paused
    /// issue. The loop drops it; [`World::missing`] asks again once the issue is
    /// back in scope and the daemon is not held.
    fn waits_for_scope(&self, effect: &Effect) -> bool {
        match effect {
            Effect::StartAgent { issue, .. }
            | Effect::RequestFix { issue, .. }
            | Effect::StartReview { issue, .. }
            | Effect::RunBugTest { issue, .. }
            | Effect::Merge { issue } => self.issues.get(issue).is_some_and(|i| self.paused(i)),
            _ => false,
        }
    }

    /// Follows the issues whose group no longer covers them. A refining one
    /// whose refiner has stopped goes back to new: it has no plan, and a refiner
    /// started when it comes back must wait for a free slot like any other. A
    /// ready one another group covers goes to that group: it has a plan and holds
    /// no agent or folder, so nothing ties it to the group that refined it.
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
                    if let Some(g) = self.groups.values().find(|g| self.takes(g, i)) {
                        moved.push((i.id.clone(), g.id.clone()));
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

    /// Whether a group works on an issue: one of its projects, and one of its
    /// milestones when it names any.
    /// An issue of a project the configuration no longer lists is in no
    /// group's scope ([`Event::ProjectRemoved`]).
    pub(crate) fn in_scope(&self, group: &Group, issue: &Issue) -> bool {
        self.unlisted(group, issue).is_none() && !self.project_leaving(issue)
    }

    /// Whether `group` may take `issue` on: it is in its scope, and the
    /// configuration still lists the group ([`Event::GroupRemoved`]). A leaving
    /// group's issues in the loop stay in its scope and finish.
    pub(crate) fn takes(&self, group: &Group, issue: &Issue) -> bool {
        !group.leaving && self.in_scope(group, issue)
    }

    /// What `group` does not list that it would need to for `issue` to be in its
    /// scope; `None` when it is. Its project or area comes first, since without
    /// it the milestone does not matter. An issue whose milestone the group does
    /// not list is in its scope all the same when the group needs it
    /// ([`World::needed_by`]).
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

    /// Whether `group` takes `issue` because work depends on it: an open issue
    /// some group's lists take, in any project, depends on it, directly or
    /// through other open issues no group's lists take but some group covers
    /// the project or area of. `issue` is open, in a project or area `group`
    /// covers, and no group's lists take it, since the issues an issue waits
    /// on are worked, first ([`World::order`]), and not left out of every scope.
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
                .filter(|i| i.stage != Stage::Done && i.depends_on.contains(on));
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

    /// The order `group` works its issues in, as each one's place: the open
    /// issues it holds or would take, in milestone order, then the tracker's
    /// order, then the key ([`World::rank`]), each after the open issues it
    /// depends on ([`World::dependencies_first`]). Refining, authors and build
    /// slots all go by it, so what an issue waits on comes first at each.
    pub(crate) fn order(&self, group: &Group) -> BTreeMap<IssueId, usize> {
        let mut open: Vec<&Issue> = self
            .issues
            .values()
            .filter(|i| {
                i.stage != Stage::Done
                    && (i.group.as_ref() == Some(&group.id) || self.in_scope(group, i))
            })
            .collect();
        open.sort_by_key(|i| Self::rank(group, i));
        self.dependencies_first(open)
            .into_iter()
            .enumerate()
            .map(|(n, i)| (i.id.clone(), n))
            .collect()
    }

    /// `issues`, in their order, with what each depends on and is still open
    /// moved ahead of it, followed through open issues that are not among them,
    /// so what an issue waits on is worked first. A cycle keeps the order it is
    /// met in.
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
        for id in &issue.depends_on {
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
    /// on one machine, since one author has to reach every one: the machine of the
    /// first repository's folder. `None` when no such machine has them all, so two
    /// issues cannot each hold half of what the other needs. A folder no issue
    /// holds is not free while an agent that held it runs ([`Self::in_use`]), nor
    /// while its worktree is being removed ([`Folder::removing`]) or its switch
    /// back is owed ([`Folder::switch_back`]), and one the configuration no
    /// longer lists is never free.
    pub(crate) fn free_folders(
        &self,
        repos: &[ProjectId],
        may: impl Fn(&Folder) -> bool,
    ) -> Option<Vec<FolderId>> {
        let (first, others) = repos.split_first()?;
        let in_use = self.in_use();
        // A place an issue holds, that an agent which held it still uses,
        // whose worktree is being removed, or whose switch back is owed, is
        // free under no folder's name: two entries for one path on one
        // machine, as a configuration that moved a worktree may leave, never
        // give it to two authors, nor to one while the removal may still
        // delete it or the switch back change its branch.
        let place = |f: &Folder| (f.machine.clone(), f.path.trim_end_matches('/').to_string());
        let taken: BTreeSet<(MachineId, String)> = self
            .folders
            .values()
            .filter(|f| f.holder.is_some() || in_use.contains(&f.id) || f.switch_back.is_some())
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
        machine.0 == LOCAL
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
    fn place(&mut self) -> Vec<Effect> {
        let mut out = Vec::new();
        if self.held {
            return out;
        }
        let groups: Vec<Group> = self.groups.values().cloned().collect();
        for group in &groups {
            // A group that refines takes new issues; one that authors places
            // authors on ready ones (decision 127).
            if group.does(Step::Refine) {
                out.extend(self.take_for_refining(group));
            }
            if group.does(Step::Author) {
                out.extend(self.place_authors(group));
            }
        }
        out
    }

    /// Takes the new issues `group` covers for refining, as many as its
    /// `refining_at_once` leaves room for, and starts their refiners: in the
    /// group's order, each after the issues it depends on.
    fn take_for_refining(&mut self, group: &Group) -> Vec<Effect> {
        let mut out = Vec::new();
        {
            let refining = self
                .issues
                .values()
                .filter(|i| i.group.as_ref() == Some(&group.id) && i.stage == Stage::Refining)
                .count();
            let mut new: Vec<&Issue> = self
                .issues
                .values()
                .filter(|i| i.stage == Stage::New && i.group.is_none() && self.takes(group, i))
                .filter(|i| !self.stopped_issues.contains_key(&i.id))
                .collect();
            let order = self.order(group);
            new.sort_by_key(|i| (order.get(&i.id).copied().unwrap_or(usize::MAX), &i.id));
            let take: Vec<IssueId> = new
                .iter()
                .take(group.refining_at_once.saturating_sub(refining))
                .map(|i| i.id.clone())
                .collect();
            for id in take {
                if let Some(i) = self.issues.get_mut(&id) {
                    i.group = Some(group.id.clone());
                    i.stage = Stage::Refining;
                    out.push(Effect::StartAgent {
                        group: group.id.clone(),
                        role: Role::Refiner,
                        issue: id,
                        folder: None,
                    });
                }
            }
        }
        out
    }

    /// Places an author on each ready issue `group` authors once a work folder
    /// is free in every repository it changes: the issue moves to the group,
    /// which holds it from then on. An author starts in a worktree or main
    /// folder only once that folder is prepared for the issue
    /// ([`Effect::Prepare`]).
    fn place_authors(&mut self, group: &Group) -> Vec<Effect> {
        let mut out = Vec::new();
        {
            let mut ready: Vec<&Issue> = self
                .issues
                .values()
                .filter(|i| {
                    i.stage == Stage::Ready
                        && self.stage_group(i, Step::Author).as_ref() == Some(&group.id)
                        && !self.stopped_issues.contains_key(&i.id)
                        && self.start_waits(group, i).is_empty()
                })
                .collect();
            let order = self.order(group);
            ready.sort_by_key(|i| (order.get(&i.id).copied().unwrap_or(usize::MAX), &i.id));
            let ready: Vec<IssueId> = ready.iter().map(|i| i.id.clone()).collect();
            for id in ready {
                let Some(mut picked) = self.issues.get(&id).and_then(|i| self.author_folders(i))
                else {
                    continue;
                };
                for f in &picked {
                    if let Some(f) = self.folders.get_mut(f) {
                        f.holder = Some(id.clone());
                    }
                }
                // The machine of its first folder, where its author builds,
                // had a free slot ([`World::author_folders`]); it takes it.
                if let Some(f) = picked.first().and_then(|f| self.folders.get(f)) {
                    self.slot_holders.insert(id.clone(), f.machine.clone());
                }
                if let Some(i) = self.issues.get_mut(&id) {
                    let first = picked.remove(0);
                    i.folder = Some(first.clone());
                    i.other_folders = picked;
                    i.stage = Stage::Working;
                    i.group = Some(group.id.clone());
                }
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
        let unready: Vec<Effect> = i
            .folder
            .iter()
            .chain(&i.other_folders)
            .filter(|f| self.folders.get(*f).is_some_and(|f| !f.ready_for(issue)))
            .map(|f| Effect::Prepare {
                issue: issue.clone(),
                folder: f.clone(),
            })
            .collect();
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
mod tests;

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
#[path = "world_rounds_tests.rs"]
mod rounds;

#[cfg(test)]
#[path = "world_revision_tests.rs"]
mod revision;

#[cfg(test)]
#[path = "world_slots_tests.rs"]
mod slots;
