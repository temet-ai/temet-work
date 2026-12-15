//! What this daemon may write and decide when several daemons share one
//! store: each writes the rows of the streams it holds, and starts agents,
//! merges and investigations only under its own claims.

use std::collections::{BTreeMap, BTreeSet};

use crate::effect::Effect;
use crate::ids::{IssueId, ProjectId};
use crate::objects::{Object, ObjectKey};
use crate::stream::Stream;
use crate::world::World;

/// The claims this daemon holds, as its store last granted or renewed them, and what pauses its
/// work. It is not built from events and not stored. A world without it is a lone daemon's,
/// which writes and decides everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Claims {
    /// The name this daemon goes by in the store, which the ids of the agents
    /// it starts carry, so two daemons never give out the same one.
    pub daemon: String,
    /// Whether it holds its own origin stream: the problems only it observes.
    pub origin: bool,
    /// Whether it holds the global stream: settings, groups, rules, folders,
    /// investigations and outside clients' writes.
    pub global: bool,
    /// The projects it holds: their own events, and the issues of theirs that
    /// no other daemon holds.
    pub projects: BTreeSet<ProjectId>,
    /// The issues it holds, which it alone works.
    pub issues: BTreeSet<IssueId>,
    /// The streams other daemons hold, with each one's name.
    pub others: BTreeMap<Stream, String>,
    /// Why it decides nothing now, when it does not: its claims went
    /// unrenewed too long, so another daemon may be taking them over.
    pub paused: Option<String>,
    /// The projects whose work it has paused, each with why: an event its
    /// build cannot read, until it is upgraded.
    pub paused_projects: BTreeMap<ProjectId, String>,
}

impl Claims {
    /// Whether this daemon writes the events and rows of `stream`: it holds
    /// it, or no other daemon does and it holds what covers it.
    pub fn writes(&self, stream: &Stream) -> bool {
        let free = |s: &Stream| !self.others.contains_key(s);
        let project = |p: &ProjectId| {
            self.projects.contains(p) || (self.global && free(&Stream::Project(p.clone())))
        };
        match stream {
            Stream::Global => self.global,
            Stream::Project(p) => project(p),
            Stream::Issue(i) => self.issues.contains(i) || (free(stream) && project(&i.project)),
            Stream::Origin(daemon) => self.origin && *daemon == self.daemon,
        }
    }

    /// The daemon that holds a project, and why its work is paused when this one does.
    pub fn project_holder(&self, project: &ProjectId) -> (Option<&str>, Option<&str>) {
        if !self.projects.contains(project) {
            let other = self.others.get(&Stream::Project(project.clone()));
            return (other.map(String::as_str), None);
        }
        let paused = self
            .paused
            .as_ref()
            .or_else(|| self.paused_projects.get(project));
        (Some(&self.daemon), paused.map(String::as_str))
    }

    /// Whether this daemon decides for `stream` now: it holds it, and neither
    /// it nor the stream's project is paused. An issue is decided only under
    /// its own claim, never under its project's alone.
    pub fn decides(&self, stream: &Stream) -> bool {
        if self.paused.is_some() {
            return false;
        }
        match stream {
            Stream::Global => self.global,
            Stream::Project(p) => {
                self.projects.contains(p) && !self.paused_projects.contains_key(p)
            }
            Stream::Issue(i) => {
                self.issues.contains(i) && !self.paused_projects.contains_key(&i.project)
            }
            Stream::Origin(_) => self.writes(stream),
        }
    }

    /// Which of 16 slots the decisions this daemon numbers fall in, from its
    /// name, so two daemons deciding at once never take the same number.
    fn slot(&self) -> u64 {
        self.daemon
            .bytes()
            .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)))
            % DECISION_SLOTS
    }
}

/// How many daemons' decisions interleave in the numbers.
const DECISION_SLOTS: u64 = 16;

impl World {
    /// The stream of what only this daemon observes.
    pub fn origin(&self) -> Stream {
        Stream::Origin(
            self.claims
                .as_ref()
                .map_or_else(String::new, |c| c.daemon.clone()),
        )
    }

    /// Whether this daemon writes `stream` ([`Claims::writes`]); a lone
    /// daemon writes every stream.
    pub fn writes(&self, stream: &Stream) -> bool {
        self.claims.as_ref().is_none_or(|c| c.writes(stream))
    }

    pub(crate) fn holds_claim(&self, stream: &Stream) -> bool {
        self.claims.as_ref().is_none_or(|c| c.decides(stream))
    }

    /// Whether this daemon carries `effect` out: one about an issue under that issue's
    /// claim, one about a group under the global claim, worktree upkeep as
    /// [`World::minds`] says, and no start on a machine it does not look after.
    pub fn acts_on(&self, effect: &Effect) -> bool {
        if self.claims.is_none() {
            return true;
        }
        if self.shared()
            && self
                .start_machine(effect)
                .is_some_and(|m| !self.reaches(&m))
        {
            return false;
        }
        let issue = |i: &IssueId| self.holds_claim(&Stream::Issue(i.clone()));
        match effect {
            Effect::StartAgent { issue: i, .. }
            | Effect::Retitle { issue: i, .. }
            | Effect::ComparePlan { issue: i, .. }
            | Effect::PublishPlan { issue: i }
            | Effect::BlockedBy { issue: i, .. }
            | Effect::KeepPrompt { issue: i, .. }
            | Effect::RequestFix { issue: i, .. }
            | Effect::StartReview { issue: i, .. }
            | Effect::RunStage { issue: i, .. }
            | Effect::RunBugTest { issue: i, .. }
            | Effect::ReadOpened { issue: i, .. }
            | Effect::ReadHandover { issue: i, .. }
            | Effect::PrepareReview { issue: i, .. }
            | Effect::RunMergeCheck { issue: i, .. }
            | Effect::Merge { issue: i }
            | Effect::Reopen { issue: i }
            | Effect::Close { issue: i }
            | Effect::CloseFinding { issue: i }
            | Effect::Brief { issue: i, .. }
            | Effect::Tell { issue: i, .. }
            | Effect::ReadIssueBranches { issue: i, .. }
            | Effect::Prepare { issue: i, .. } => issue(i),
            Effect::RequestVerdict { read } => issue(&read.issue),
            Effect::CheckWorkflow(read) => issue(&read.issue),
            Effect::CheckReady { event } => self.holds_claim(&self.stream(event)),
            Effect::Discuss { issue, .. } => self.decides(&Stream::Issue(issue.clone())),
            Effect::ResumeAgent { agent, .. } => self.decides_manual_agent(agent),
            Effect::StopAgent { agent } => self.looks_after(agent),
            Effect::File {
                part_of: Some(parent),
                ..
            } => issue(parent),
            Effect::Summarize(_)
            | Effect::Investigate { .. }
            | Effect::File { .. }
            | Effect::Analyse { .. }
            | Effect::Replay { .. }
            | Effect::CheckStages { .. }
            | Effect::Lesson { .. }
            | Effect::ForgetLesson { .. } => self.decides(&Stream::Global),
            Effect::Tidy { project, dry_run } => self.allow_tidy(project, *dry_run).is_ok(),
            Effect::RunSchedule { project, .. } | Effect::RunAfterMerge { project } => {
                self.decides(&Stream::Project(project.clone()))
            }
            Effect::RemoveWorktree {
                folder,
                project,
                machine,
                ..
            } => {
                let kept = self.folders.get(folder).map(|f| self.keeper(f));
                self.minds(Some(project), machine, kept)
            }
            Effect::RemoveReaders {
                project, machine, ..
            } => self.minds(Some(project), machine, None),
            Effect::ReadIssue { issue } => self.writes(&Stream::Project(issue.project.clone())),
            Effect::ListCases { project, .. }
            | Effect::FindCase { project, .. }
            | Effect::ReadCaseText { project, .. }
            | Effect::RunCase { project, .. } => self.writes(&Stream::Project(project.clone())),
            Effect::SwitchBack { machine, path } => {
                let folder = self
                    .folders
                    .values()
                    .find(|f| &f.machine == machine && &f.path == path);
                self.minds(
                    folder.map(|f| &f.project),
                    machine,
                    folder.map(|f| self.keeper(f)),
                )
            }
            Effect::ReadCorpus { ask } => match &ask.subject {
                crate::corpus::Subject::Step { issue: i, .. } => issue(i),
                crate::corpus::Subject::Agent { .. } => true,
            },
            Effect::Run { .. }
            | Effect::ReadConfig { .. }
            | Effect::ReadWork { .. }
            | Effect::KeepTexts { .. }
            | Effect::KeepCaseBody { .. }
            | Effect::ReleaseFolder { .. }
            | Effect::Notify { .. }
            | Effect::Noted { .. } => true,
        }
    }

    /// Whether this daemon looks after `agent`: nudges it, stops it and
    /// continues it after a usage limit.
    pub fn looks_after(&self, agent: &crate::ids::AgentId) -> bool {
        if self.agents.get(agent).is_some_and(|a| a.by_person) {
            self.decides_manual_agent(agent)
        } else {
            self.holds_claim(&self.agent_stream(agent))
        }
    }

    fn decides_manual_agent(&self, agent: &crate::ids::AgentId) -> bool {
        self.decides(&self.agent_stream(agent))
    }

    /// The active owner of a stream, including the project owner for unclaimed closed issues.
    pub fn decides(&self, stream: &Stream) -> bool {
        if self.holds_claim(stream) {
            return true;
        }
        let Stream::Issue(issue) = stream else {
            return false;
        };
        self.issues
            .get(issue)
            .is_some_and(|i| i.stage == crate::model::Stage::Done)
            && self.writes(stream)
            && self.holds_claim(&Stream::Project(issue.project.clone()))
    }

    /// The stops this daemon owes for agents it started on a stream another
    /// daemon now holds: an issue's agents once that issue's claim moved, and
    /// those on no issue once the global claim did.
    pub fn let_go(&self) -> Vec<Effect> {
        if self.claims.is_none() {
            return Vec::new();
        }
        self.agents
            .values()
            .filter(|a| self.must_let_go(a))
            .map(|a| Effect::StopAgent {
                agent: a.id.clone(),
            })
            .collect()
    }

    /// Whether this daemon must stop its own live agent after another daemon took the stream.
    pub fn must_let_go(&self, agent: &crate::model::Agent) -> bool {
        agent.discussion.is_none()
            && agent.state != crate::model::AgentState::Ended
            && self.claims.as_ref().is_some_and(|claims| {
                claims.others.contains_key(&self.agent_stream(&agent.id))
                    && Self::started_by(claims, agent)
            })
    }

    /// Whether the daemon of `claims` gave `agent` its id
    /// ([`World::agent_id`]).
    fn started_by(claims: &Claims, agent: &crate::model::Agent) -> bool {
        !claims.daemon.is_empty()
            && agent
                .id
                .0
                .strip_prefix(&format!("{}-{}-", agent.role.name(), claims.daemon))
                .is_some_and(|n| n.parse::<u64>().is_ok())
    }

    /// The stream of `agent`'s issue, or the global stream for one on none,
    /// as an investigator, or one the world does not know.
    fn agent_stream(&self, agent: &crate::ids::AgentId) -> Stream {
        self.agents
            .get(agent)
            .and_then(|a| a.issue.clone())
            .map_or(Stream::Global, Stream::Issue)
    }

    /// The stream whose holder writes the row of `key`: an issue's rows under the issue, a
    /// project's under the project, the rest under the global stream. `object` is the row's value,
    /// naming the issue of an agent or decision the world may no longer hold.
    pub fn owner(&self, key: &ObjectKey, object: Option<&Object>) -> Stream {
        let issue = |i: &IssueId| Stream::Issue(i.clone());
        let project = |p: &ProjectId| Stream::Project(p.clone());
        let agent = |a: &crate::ids::AgentId| match object {
            Some(Object::Agent(x)) => x.issue.as_ref().map_or(Stream::Global, issue),
            _ => self.agent_stream(a),
        };
        match key {
            ObjectKey::SummaryBody(i) => project(&i.project),
            ObjectKey::SummaryInput(i) => issue(i),
            ObjectKey::SummaryHistory(_)
            | ObjectKey::SummaryBudget
            | ObjectKey::Log
            | ObjectKey::Held
            | ObjectKey::HeldSince
            | ObjectKey::Applied
            | ObjectKey::Counters
            | ObjectKey::PlainModels
            | ObjectKey::AsOf
            | ObjectKey::Gone(_)
            | ObjectKey::Area(_)
            | ObjectKey::Group(_)
            | ObjectKey::Investigation(_)
            | ObjectKey::Analysis(_)
            | ObjectKey::Offering(_)
            | ObjectKey::Fall(_)
            | ObjectKey::Trends
            | ObjectKey::Setting(_)
            | ObjectKey::SettingRevision(_)
            | ObjectKey::MirrorRevision(_)
            | ObjectKey::SlotGrant(_)
            | ObjectKey::MachineSlots(_)
            | ObjectKey::Quota(_)
            | ObjectKey::Health(_)
            | ObjectKey::Account(_)
            | ObjectKey::PersonalSchedules(_)
            | ObjectKey::Variant(_)
            | ObjectKey::Experiment(_)
            | ObjectKey::Write(_) => Stream::Global,
            ObjectKey::Merge(key) => key.stream(),
            ObjectKey::Tidy(stream) | ObjectKey::Notices(stream) => stream.clone(),
            ObjectKey::Listing(machine) => Stream::Origin(machine.0.clone()),
            ObjectKey::SlotRequest(slot) => slot.owner.clone(),
            ObjectKey::Launches(key) => key.stream(),
            ObjectKey::Record(p, _, _) | ObjectKey::RecordTop(p) | ObjectKey::Text(p, _) => {
                crate::records::stream_of(p)
            }
            ObjectKey::Project(p)
            | ObjectKey::ProjectFile(p)
            | ObjectKey::RepositoryFeed(p)
            | ObjectKey::Milestones(p)
            | ObjectKey::Channel(p)
            | ObjectKey::ScheduleRun(p, _)
            | ObjectKey::ScheduleReport(p, _, _)
            | ObjectKey::ScheduleQueue(p)
            | ObjectKey::MilestoneRun(p, _)
            | ObjectKey::Lease(p, _, _)
            | ObjectKey::CaseProject(p)
            | ObjectKey::Case(p, _)
            | ObjectKey::CaseBody(p, _) => project(p),
            ObjectKey::Issue(i)
            | ObjectKey::Plan(i)
            | ObjectKey::Round(i, _)
            | ObjectKey::StoppedIssue(i)
            | ObjectKey::SlotHolder(i)
            | ObjectKey::Workflow(i)
            | ObjectKey::Step(i, _) => issue(i),
            ObjectKey::Agent(a) | ObjectKey::Activity(a) | ObjectKey::PersonStop(a) => agent(a),
            ObjectKey::Folder(f) => match object {
                Some(Object::Folder(x)) => project(&x.project),
                _ => self
                    .folders
                    .get(f)
                    .map_or(Stream::Global, |x| project(&x.project)),
            },
            ObjectKey::Decision(d) => {
                let of = |x: &crate::model::Decision| match x.kind {
                    crate::model::DecisionKind::Experiment { .. } => Stream::Global,
                    _ => issue(&x.issue),
                };
                match object {
                    Some(Object::Decision(x)) => of(x),
                    _ => self.decisions.get(d).map_or(Stream::Global, of),
                }
            }
            ObjectKey::Rule(r) => match object {
                Some(Object::Rule(x)) => issue(&x.issue),
                _ => self
                    .rules
                    .get(r)
                    .map_or(Stream::Global, |x| issue(&x.issue)),
            },
            ObjectKey::Note(n) => match object {
                Some(Object::Note(x)) => issue(&x.issue),
                _ => self
                    .notes
                    .get(n)
                    .map_or(Stream::Global, |x| issue(&x.issue)),
            },
        }
    }

    /// The id the next agent of `role` gets as its `n`th: `ROLE-N` for a lone
    /// daemon, and `ROLE-DAEMON-N` for one that shares its store, so two
    /// daemons starting agents at once never give out one id twice.
    pub(crate) fn agent_id(&self, role: crate::model::Role, n: u64) -> crate::ids::AgentId {
        match &self.claims {
            Some(c) if !c.daemon.is_empty() => {
                crate::ids::AgentId::new(format!("{}-{}-{n}", role.name(), c.daemon))
            }
            _ => crate::ids::AgentId::new(format!("{}-{n}", role.name())),
        }
    }

    /// `n`, or for a daemon that shares its store the first number from `n`
    /// in its own slot ([`Claims::slot`]).
    pub(crate) fn decision_number(&self, n: u64) -> u64 {
        match &self.claims {
            Some(c) => {
                let slot = c.slot();
                n + (slot + DECISION_SLOTS - n % DECISION_SLOTS) % DECISION_SLOTS
            }
            None => n,
        }
    }
}
