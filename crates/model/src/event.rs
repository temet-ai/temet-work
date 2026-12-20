//! What happened, as the parts and people report it. The loop's state is built
//! from these alone, in order.

use crate::ids::{
    AgentId, DecisionId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId, RuleId,
};
use crate::model::{AgentSpec, AgentState, Channel, Decision, FolderKind, Plan, Role, Rule, Step};
use crate::sender::Digest;
use crate::settings::{Scope, Value};

/// The reviewer's answer for one round.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Verdict {
    /// The change is good.
    Approve,
    /// The change needs work; each point says what and where.
    Block {
        /// What must change.
        points: Vec<String>,
    },
}

/// Measurements recorded with a code review verdict.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReviewReport {
    /// Each repository's change size.
    pub size: Option<Vec<crate::tests_changed::ChangeSize>>,
    /// Files opened by the reviewer.
    pub opened: Option<Vec<String>>,
    /// Milliseconds since the reviewer started the round.
    pub took_ms: Option<u64>,
}

impl Event {
    /// The issue for a verdict that records the files its reviewer opened.
    pub fn measured_review(&self) -> Option<&IssueId> {
        match self {
            Self::ReviewFinished { issue, .. }
            | Self::SeatReviewRecorded {
                issue,
                report: Some(_),
                ..
            } => Some(issue),
            _ => None,
        }
    }

    /// Records the elapsed review time before the opened-file read.
    pub fn set_review_time(&mut self, elapsed: Option<u64>) {
        match self {
            Self::ReviewFinished { took_ms, .. }
            | Self::SeatReviewRecorded {
                report: Some(ReviewReport { took_ms, .. }),
                ..
            } => *took_ms = elapsed,
            _ => {}
        }
    }
}

/// One thing that happened.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Event {
    TidyProof {
        issue: IssueId,
        proof: Box<crate::tidy::Proof>,
    },
    TidyStarted {
        reservation: Box<crate::tidy::Reservation>,
    },
    Tidied {
        report: Box<crate::tidy::Report>,
    },
    TidyFinished {
        request: u64,
    },
    IssueBodyObserved {
        issue: IssueId,
        hash: String,
        excerpt: String,
    },
    SummaryStarted {
        reservation: crate::summary::Reservation,
    },
    SummarySettled {
        reservation: crate::summary::Reservation,
        outcome: Option<Result<crate::summary::Summary, crate::summary::Failure>>,
        /// The masked first lines of what a failed call wrote.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        said: Option<String>,
        /// Whether a failed call is known not to have reached the model.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unsent: bool,
    },

    /// Changes to a project's source observations and delivery aliases.
    RepositoryObserved {
        project: ProjectId,
        update: Box<crate::repository_change::Update>,
    },
    /// One public change in a configured repository.
    RepositoryChanged {
        change: Box<crate::repository_change::Change>,
    },
    PersonalSchedulesSet {
        definitions: crate::schedule::Personal,
    },
    ScheduleChanged {
        project: ProjectId,
        name: String,
        change: Box<crate::schedule::Change>,
    },
    /// A work folder exists for a project on a machine.
    FolderAdded {
        /// The folder.
        folder: FolderId,
        /// Its project.
        project: ProjectId,
        /// Its machine.
        machine: MachineId,
        /// Where it is on that machine.
        path: String,
        /// What kind of checkout it is; a hand-made clone in older logs.
        #[serde(default, skip_serializing_if = "FolderKind::is_clone")]
        kind: FolderKind,
    },
    /// Whether a work folder's checkout may be cloned by the daemon when it is
    /// not there yet: the machine file gave `folders_in` for it instead of a
    /// `path` ([`crate::model::Folder::clones`]).
    FolderClones {
        /// The folder.
        folder: FolderId,
        /// Whether its checkout is cloned when missing.
        clones: bool,
    },
    /// The machine whose file lists a work folder that is on another machine
    /// ([`crate::model::Folder::keeper`]).
    FolderKept {
        /// The folder.
        folder: FolderId,
        /// The machine whose daemon looks after it.
        keeper: MachineId,
    },
    /// The machine every older object calls `local`, and what a stage file or a
    /// setting still does ([`crate::world::Counters::local`]).
    LocalNamed {
        /// Its name.
        machine: MachineId,
    },
    /// What a machine's file lists now ([`crate::listing`]).
    MachineListed {
        /// The machine.
        machine: MachineId,
        /// The whole list.
        listing: Box<crate::listing::Listing>,
    },
    /// Where an issue that more than one machine can work is worked, by the daemon
    /// that claimed it ([`crate::model::Issue::home`]).
    IssueHomed {
        /// The issue.
        issue: IssueId,
        /// The machine of the daemon that holds it.
        machine: MachineId,
    },
    /// A worktree or main folder was made ready for an issue's author, who may
    /// start there.
    FolderPrepared {
        /// The folder.
        folder: FolderId,
        /// The issue it was prepared for.
        issue: IssueId,
        /// The commit its HEAD was at once it was ready, when the part that
        /// prepares it says; none in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
    },
    /// The code host's copy of a project's repository was read at the head of
    /// its default branch: its `.temet-work/config.toml` and the brief files it
    /// names. A file that does not parse leaves the last good one in place.
    ProjectFileRead {
        /// The project.
        project: ProjectId,
        /// The commit at the head of the default branch it was read at.
        commit: String,
        /// The file's text; none when that commit has no such file, so every
        /// key takes its default.
        #[serde(default)]
        text: Option<String>,
        /// The text of each brief file the file names that is at that commit,
        /// by its path in the repository.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        briefs: std::collections::BTreeMap<String, String>,
    },
    /// The stage file of a project is in the commit just read and could not be read: the
    /// project runs on the default stages until it is.
    FlowFileUnread {
        /// The project.
        project: ProjectId,
        /// The commit.
        commit: String,
        /// Why, without what git printed.
        why: String,
    },
    /// The commits that reached a project's default branch since the last report, each with its pull
    /// request, the issues it closes and the commits it reverts. Reported only once every pull
    /// request lookup of the range succeeded, so the commits and the cursor move together.
    Landed {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        baseline: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        history: Vec<crate::history::Record>,
        /// The project.
        project: ProjectId,
        /// The commit on the default branch the report goes up to.
        upto: String,
        /// The commits, oldest first; empty for the report that only marks
        /// where counting starts.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        commits: Vec<crate::model::LandedCommit>,
    },
    /// The configuration no longer lists a work folder. No new author starts in
    /// it; an issue that holds it keeps it until it lets it go, and then it goes.
    FolderRemoved {
        /// The folder.
        folder: FolderId,
    },
    /// The worktree of a work folder the configuration no longer listed was
    /// removed from its checkout ([`crate::Effect::RemoveWorktree`]). Until
    /// this is in, no author is placed in the folder.
    WorktreeRemoved {
        /// The folder.
        folder: FolderId,
    },
    /// Releases the slot while leaving a dirty worktree or one on a retired machine.
    WorktreeLeft {
        /// The folder.
        folder: FolderId,
    },
    /// The switch back of the main folder at `path` on `machine` ran to its end
    /// ([`crate::Effect::SwitchBack`]), and the folder is free for the next
    /// issue.
    SwitchBackFinished {
        /// The machine it is on.
        machine: MachineId,
        /// Where it is.
        path: String,
    },
    /// The configuration no longer lists a project. Its issues are no longer
    /// synced or taken for refining; those an agent works on finish, and then it
    /// goes with its new and ready issues.
    ProjectRemoved {
        /// The project.
        project: ProjectId,
    },
    /// The configuration no longer lists a group. It takes no new issue and
    /// starts no investigation; its issues in the loop finish, and then it goes.
    /// A [`Event::GroupCreated`] for it puts it back.
    GroupRemoved {
        /// The group.
        group: GroupId,
    },
    /// A new log was started. Its id labels the terminals its agents run in, so
    /// two daemons, or a daemon and an older log, never take each other's agents.
    LogStarted {
        /// The log's id.
        id: String,
    },
    /// From here on a review's Block goes to the arbiter, a Fix ruling sends
    /// only its upheld points and merges once CI passes, and a send-back to the
    /// author renews it past `fresh_at`. Recorded once, when the daemon starts.
    LoopRulesChanged,
    /// Saved issue stages take effect at the next execution boundary.
    IssueFlowsEnabled,
    AfterMergeStagesEnabled,
    /// From here on an author whose ladder ends goes back to its group's agent only from
    /// a model its plan changed; before it, from any other model or runtime.
    StageModelsKept,
    /// A project was added, or its tracker changed.
    ProjectAdded {
        /// The project.
        project: ProjectId,
        /// The id of the tracker service that holds its issues.
        tracker: String,
        /// The tracker's own name for it.
        name: String,
        /// The id of the code-host service that holds its pull requests; the
        /// tracker's when left out.
        #[serde(default)]
        code_host: Option<String>,
        /// The code host's name for the repository; the tracker's name when left out.
        #[serde(default)]
        repo: Option<String>,
    },
    /// An area was defined, or changed.
    AreaDefined {
        /// The area.
        area: ProjectId,
        /// Its name as shown.
        name: String,
        /// The repositories in it.
        projects: Vec<ProjectId>,
        /// The tracker service that holds its own issues; empty for none.
        #[serde(default)]
        tracker: String,
        /// The tracker's own name for its project.
        #[serde(default)]
        tracker_name: String,
    },
    /// A setting was given a value at one level, for one role or for every role.
    SettingSet {
        /// The level it is set at.
        scope: Scope,
        /// The role it is for; none for every role.
        role: Option<Role>,
        /// The setting.
        key: String,
        /// Its value.
        value: Value,
        /// Who set it: `file`, `person`, or an agent's id.
        by: String,
    },
    /// A setting's value at one level was removed, so the next level answers.
    SettingUnset {
        /// The level.
        scope: Scope,
        /// The role it was for; none for every role.
        role: Option<Role>,
        /// The setting.
        key: String,
        /// Who removed it.
        by: String,
    },
    /// A project's commands were set. Older logs hold these; `ci` is read as a
    /// project-level setting. temet-work no longer deploys, so `deploy`,
    /// `verify` and `run_in` are not read.
    ProjectCommandsSet {
        /// The project.
        project: ProjectId,
        /// Not read: the command once run after a merge.
        #[serde(default)]
        deploy: Option<String>,
        /// Not read: the command once run after a deploy.
        #[serde(default)]
        verify: Option<String>,
        /// Not read: the folder both ran in.
        #[serde(default)]
        run_in: Option<String>,
        /// Whether its pull requests run CI; with none, the plan's checks are left
        /// to the reviewer. Runs CI when left out.
        #[serde(default)]
        ci: Option<bool>,
    },
    /// A group was made.
    GroupCreated {
        /// The group.
        group: GroupId,
        /// Its name.
        name: String,
        /// The projects it takes issues from.
        projects: Vec<ProjectId>,
        /// The areas it takes issues from.
        #[serde(default)]
        areas: Vec<ProjectId>,
        /// The milestones it works on, most important first; empty for all.
        milestones: Vec<MilestoneId>,
        /// How many issues it refines at once.
        refining_at_once: usize,
        /// The model its agents run, when it names one. Older logs hold this;
        /// it is read as a model setting on the group's projects and areas.
        #[serde(default)]
        model: Option<String>,
        /// Below how many issues in its work queue it starts an investigator;
        /// the default (twice its work folders) when left out, as in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        queue_low: Option<usize>,
        /// Minutes from the end of its last investigation before another may
        /// start; 120 when left out, as in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        investigate_every: Option<u64>,
        /// The stages it does; none in older logs, whose groups do every one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        does: Option<Vec<Step>>,
        /// The agent each of its roles is started as; none in older logs.
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        agents: std::collections::BTreeMap<Role, AgentSpec>,
    },
    /// The tracker reported an issue, new or changed.
    IssueSynced {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        labels: Option<Vec<String>>,
        /// The issue.
        issue: IssueId,
        /// Its title.
        title: String,
        /// Its milestone.
        milestone: Option<MilestoneId>,
        /// Issues that must be done first.
        depends_on: Vec<IssueId>,
        /// The tracker's order, oldest first.
        order: u64,
        /// Whether the tracker marks the issue's author as an outsider.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_outside: bool,
        /// Whether it is closed in the tracker.
        closed: bool,
    },
    /// A tracker listed a milestone of a project or area as open, or its due
    /// date there changed, or it stopped listing it as open. Logged only when
    /// one of these changed.
    MilestoneSynced {
        /// The project or area whose tracker lists it.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// Its due date as `YYYY-MM-DD`; none when the tracker gives none.
        due: Option<String>,
        /// The tracker's number for it, when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<u64>,
        /// Whether the tracker lists it as open; false once it is closed there or
        /// gone.
        open: bool,
    },
    /// An agent session started.
    AgentStarted {
        /// The agent.
        agent: AgentId,
        /// Its group.
        group: GroupId,
        /// Its role.
        role: Role,
        /// The issue it works on.
        issue: Option<IssueId>,
        /// Its machine.
        machine: MachineId,
        /// Its folder.
        folder: Option<FolderId>,
        /// The SHA-256 digest of the secret it was started with; none for an
        /// agent started before agents had secrets.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secret_digest: Option<Digest>,
        /// Why the loop chose a fresh session.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fresh: Option<crate::launch::Fresh>,
        /// The runtime that made its program; none in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
        /// The model its brief named; none when its settings named none, and in
        /// older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// The id its runtime was told to give its session, so the session's
        /// own file is found again after a restart; none for a runtime that
        /// takes none, and in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        /// The effort its brief named; none when it named none, and in older
        /// logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
        /// The key of its launch text, kept whole in `texts` ([`crate::records::text_key`]);
        /// none for an agent on no issue, and in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brief: Option<String>,
        /// The commit its work started from (`setup::base_of`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        /// The key of its issue's text at the start, kept whole in `texts`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        issue_text: Option<String>,
    },
    /// An agent just started ([`Event::AgentStarted`], in the same batch) is
    /// under an account the machine file declares, with that account's
    /// folder, which it keeps while it runs.
    AgentAccount {
        /// The agent.
        agent: AgentId,
        /// The account and its folder.
        account: crate::model::AgentAccount,
    },
    /// An agent just started ([`Event::AgentStarted`], in the same batch) belongs
    /// to a flow stage execution and optional reviewer seat.
    AgentStage {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        location: Option<crate::transcript::Location>,
        /// The agent.
        agent: AgentId,
        /// The flow stage name.
        stage: String,
        /// The stage execution generation.
        execution: u32,
        /// The reviewer seat name, for a reviewer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<String>,
    },
    /// Binds a session's result to its execution before completion.
    StageEntered {
        /// The issue.
        issue: IssueId,
        /// The producing session.
        stage: String,
        /// The result the following reviewers read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source_note: Option<String>,
    },
    /// A reviewer seat recorded its verdict for a named review stage execution.
    SeatReviewRecorded {
        /// The issue.
        issue: IssueId,
        /// The review stage name.
        stage: String,
        /// The review execution generation.
        generation: u32,
        /// The review round.
        round: u8,
        /// The reviewer seat name.
        seat: String,
        /// The reviewer agent that submitted the verdict; none for a person.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<AgentId>,
        /// The verdict.
        verdict: Verdict,
        /// Failed plan check numbers (1-based).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        failed: Vec<usize>,
        /// Prior round points kept open.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        open: Vec<usize>,
        /// Whether arbitration was explicitly disputed.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dispute: bool,
        /// Measurements for a single code reviewer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        report: Option<ReviewReport>,
    },
    /// A running seat or stage agent heard its current stage message.
    StageTold {
        /// The issue.
        issue: IssueId,
        /// The stage name.
        stage: String,
        /// The stage execution generation.
        generation: u32,
        /// The reviewer seat name, when targeting a reviewer seat.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        seat: Option<String>,
        /// The applied event count when the message was built.
        #[serde(default)]
        upto: u64,
    },
    /// The machine file declares an account, or changed one: a sign-in of
    /// `runtime` kept in `folder` on `machine` ([`crate::model::AccountFolder`]).
    AccountSet {
        /// Its name.
        account: String,
        /// The runtime it is a sign-in of.
        runtime: String,
        /// The machine its folder is on.
        machine: MachineId,
        /// The folder, a whole path on that machine.
        folder: String,
    },
    /// The machine file no longer declares an account. No new agent starts
    /// under it; one already running keeps it ([`crate::model::Agent::account`]).
    AccountRemoved {
        /// Its name.
        account: String,
    },
    /// An agent just started ([`Event::AgentStarted`], in the same batch) runs
    /// a corpus variant ([`crate::variants`]): the variant's id and, for each
    /// piece, where, what and the digest of its text, never the text.
    AgentVariant {
        /// The agent.
        agent: AgentId,
        /// The variant it runs.
        variant: crate::variants::VariantUsed,
    },
    /// The machine file declares a corpus variant, or changed one.
    VariantSet {
        /// Its name.
        id: String,
        /// The variant.
        variant: crate::variants::Variant,
    },
    /// The machine file no longer declares a variant. No new agent starts
    /// under it; one already running keeps it ([`crate::model::Agent::variant`]).
    VariantRemoved {
        /// Its name.
        id: String,
    },
    /// An agent's state changed.
    AgentChanged {
        /// The agent.
        agent: AgentId,
        /// Its new state.
        state: AgentState,
        /// Whether it ended because its program was lost, as to a signal or a
        /// reboot: such an end does not count toward the `starts` limit.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        lost: bool,
    },
    AgentRefusal {
        agent: AgentId,
    },
    /// An agent's last reading, logged just before its end, and kept as the
    /// agent's [`crate::model::Agent::used`].
    AgentUsed {
        /// The agent.
        agent: AgentId,
        /// The tokens it had used in all, cached input included, counted from
        /// the start of its session ([`crate::model::Reading::total_tokens`]).
        tokens: u64,
        /// What it had cost, in cents, where its runtime reports a cost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cost_cents: Option<u64>,
        /// Session counts at the last usage read.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        requests: Option<crate::model::SessionRequests>,
    },
    /// The terminal of an agent the daemon recorded as started did not start,
    /// as when its runner could not be reached: the agent ends, counting toward
    /// no limit.
    AgentNotStarted {
        /// The agent.
        agent: AgentId,
        /// Why its terminal did not start, as the runner said.
        why: String,
    },
    /// The runner part stopped an agent its issue waited on, which sat idle
    /// after its last reminder. The next agent of its role starts fresh.
    StoppedAfterReminders {
        /// The agent.
        agent: AgentId,
    },
    /// The end of a usage limit an older build recorded on an account. It is
    /// read from older logs and changes nothing.
    LimitReset {
        /// The account: a runtime on a machine.
        account: crate::model::Account,
        /// When it opened, in milliseconds since 1970.
        opens_ms: u64,
    },
    /// Admit one recovery start after an account outage cooldown.
    QuotaProbe {
        /// The quota shared by the runtime's account on every machine.
        account: crate::quota::Key,
        /// The cooldown this admission belongs to.
        retry_ms: u64,
        /// The one existing session or new start admitted.
        probe: Option<crate::outage::Probe>,
        /// As [`crate::quota::Quota::limit_only`]; absent from older logs.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        limit_only: bool,
    },
    /// The agent's runner read its recovery turn as still working after
    /// [`crate::quota::RUNS_MS`]: the account's quota wait is over.
    QuotaTurnRan {
        agent: AgentId,
    },
    /// The ordered texts prepared for a launch or sent to a running agent.
    PromptRecorded {
        issue: IssueId,
        agent: AgentId,
        receipt: Box<crate::prompt::Receipt>,
    },
    /// The session started with the selected prompt.
    PromptDelivered {
        agent: AgentId,
    },
    /// A terminal start reserved before its external work begins.
    LaunchPending {
        agent: AgentId,
    },
    /// A terminal start or cancellation has a definite outcome.
    LaunchSettled {
        agent: AgentId,
        /// Whether the agent's terminal is up; false in older logs and for a start that
        /// failed or was cancelled.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        up: bool,
    },
    /// A notice began, changed, was dismissed or ended ([`crate::notice::Record`]).
    NoticeChanged {
        /// The stream whose claimant keeps it.
        owner: crate::Stream,
        /// What happened to it.
        change: Box<crate::notice::Change>,
    },
    /// The one start admitted to test a failing account after its cooldown.
    AccountProbe {
        /// The failing account.
        account: crate::model::Account,
        /// The cooldown this attempt belongs to; stale events change nothing.
        retry_ms: u64,
        /// The eligible start, or none when its issue no longer needs it.
        probe: Option<crate::outage::Probe>,
    },
    /// A usage window an older build read for an account. It is read from
    /// older logs and changes nothing.
    UsageRead {
        /// The account: a runtime on a machine.
        account: crate::model::Account,
        /// The window as that build wrote it.
        window: serde_json::Value,
    },
    /// A person asks to start an ended agent's session again.
    AgentResumeAsked {
        agent: AgentId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
    },
    /// An agent is resumed at a person's request and stays under their control.
    AgentByPerson {
        /// The agent resumed at a person's request.
        agent: AgentId,
    },
    /// An agent carries on the earlier agent's session.
    SessionResumed {
        /// The agent.
        agent: AgentId,
        /// The agent whose session it carries on.
        from: AgentId,
        /// The session's id, which it now runs under.
        session_id: String,
    },
    /// A fresh agent started as a fork of a warm session.
    SessionForked {
        /// The agent.
        agent: AgentId,
        /// The warm session's id.
        warm: String,
    },
    /// A fresh agent was to start as a fork of a warm session and did not, for the
    /// reason given.
    SessionNotForked {
        /// The agent.
        agent: AgentId,
        /// The warm session's id.
        warm: String,
        /// Why not.
        why: String,
    },
    /// A person asked for a new warm session for a stage.
    WarmAsked {
        project: ProjectId,
        stage: String,
    },
    /// A warm session started or changed.
    WarmChanged {
        session: Box<crate::warm::Session>,
    },
    /// An agent started in place of one whose program was lost was to carry
    /// on that agent's session, and started fresh instead, for the reason
    /// given.
    SessionNotResumed {
        /// The agent.
        agent: AgentId,
        /// The agent whose session it would have carried on.
        from: AgentId,
        /// Why not.
        why: String,
    },
    /// The id a running agent's session has was learned after its start, from
    /// its runtime's own files, for a runtime that cannot be given one.
    SessionFound {
        /// The agent.
        agent: AgentId,
        /// The id.
        session_id: String,
    },
    /// The daemon typed `continue` into an agent whose turn ended on a usage
    /// limit, once its wait was over ([`crate::model::Agent::continue_ms`]); the
    /// agent is working again.
    Continued {
        /// The agent.
        agent: AgentId,
        /// When the daemon was due to send it, in milliseconds since 1970; in
        /// older logs, when the limit reset.
        #[serde(alias = "resets_ms")]
        due_ms: u64,
    },
    PlanCompared {
        issue: IssueId,
        revision: u64,
    },
    PlanPublished {
        issue: IssueId,
        result: crate::plans::Published,
    },
    PlanObserved {
        issue: IssueId,
        started: u64,
        seen: crate::plans::Entries,
        absent: crate::plans::Entries,
    },
    /// The refiner wrote an issue's plan.
    PlanWritten {
        /// The issue.
        issue: IssueId,
        /// The plan.
        plan: Plan,
    },
    /// A person refined an issue (`temet-work refine`): its title, its person's
    /// checks, and whether to send it to a refiner now. The title was written to
    /// the issue in its tracker before this was logged.
    Refined {
        /// The issue.
        issue: IssueId,
        /// The new title, when it changed; none to keep it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<String>,
        /// The person's checks, which replace those it had; an empty list
        /// removes them all, and none keeps them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        checks: Option<Vec<crate::model::Check>>,
        /// Whether it goes to a refiner now: a new issue is taken for refining,
        /// and a refined one is refined again.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        send: bool,
    },
    /// The author opened or updated the pull request.
    PullRequestReady {
        /// The issue.
        issue: IssueId,
        /// The pull request's number on the code host, from older logs, where one
        /// issue had one pull request: it is read as the first repository's.
        #[serde(default)]
        pull: Option<String>,
        /// The pull requests' numbers by repository, when the author names them.
        #[serde(default)]
        pulls: std::collections::BTreeMap<ProjectId, String>,
        /// The author's replies to the points of the review round its fix
        /// answers; empty when it sent none, and in older logs.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        replies: Vec<String>,
        /// What the ready check read of the change's tests: those removed or
        /// skipped, and the merge base and head it read at. None when no part
        /// read the change, and in older logs.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tests: Option<crate::tests_changed::ReadyTests>,
    },
    /// The result for one specific command step and checkout.
    StageRunFinished {
        issue: IssueId,
        step: u32,
        result: crate::stage_run::Report,
    },
    /// The plan's bug test of an issue ran, or could not run, at the merge
    /// base and at the head of a review round's change. The round's review,
    /// held for it, starts; one for a round no longer waiting changes nothing.
    BugTestRan {
        /// The issue.
        issue: IssueId,
        /// The review round it ran for.
        round: u8,
        /// The two runs.
        run: crate::tests_changed::BugRun,
    },
    /// What the author `from`, whom a new author replaces, pushed and posted on
    /// the issue's pull requests was read, or could not be; the new author's
    /// held start goes ahead.
    HandoverRead {
        /// The issue.
        issue: IssueId,
        /// The replaced author.
        from: AgentId,
        /// What each pull request got.
        repos: Vec<crate::handover::RepoHandover>,
        /// Why it could not be read; none when it was.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unread: Option<String>,
    },
    /// A continued session's review baseline or a round's single verdict request.
    ReviewMetered {
        /// The issue under review.
        issue: IssueId,
        /// The review budget decision.
        meter: crate::model::ReviewMeter,
    },
    /// What an issue's agent was to hear reached it: the fixes, or a new round.
    Told {
        /// The issue.
        issue: IssueId,
        /// The count of events applied when the message was written (`crate::World::applied`):
        /// the agent heard the notes written up to it. 0 in older logs, where it heard every note
        /// applied by its arrival.
        #[serde(default, skip_serializing_if = "crate::event::is_zero")]
        upto: u64,
    },
    /// An agent of an issue sent the agent of another role on it a message
    /// (`temet-work tell`). It moves no stage.
    MessageSent {
        /// The message, with its number on the issue.
        message: crate::model::Message,
    },
    /// An agent of an issue put a question to its arbiter
    /// (`temet-work arbitrate`), or the runner raised one for an agent that
    /// stopped moving. The issue needs an arbiter until it is ruled.
    QuestionAsked {
        /// The issue.
        issue: IssueId,
        /// The question, with its number on the issue.
        question: crate::model::Question,
    },
    /// A message reached the agent it was for: typed into its terminal once
    /// its turn ended, or given as the first prompt of the session resumed to
    /// hear it (`resumed`).
    MessageHeard {
        /// The issue.
        issue: IssueId,
        /// The message's number on the issue.
        message: u32,
        /// The agent it reached.
        agent: AgentId,
        /// Whether it was the first prompt of a resumed session.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        resumed: bool,
    },
    /// A message cannot reach its role: its resume or delivery failed, for the
    /// reason given. No fresh agent starts in its place.
    MessageNotHeard {
        /// The issue.
        issue: IssueId,
        /// The message's number on the issue.
        message: u32,
        /// Why.
        why: String,
    },
    /// The reviewer finished a round.
    ReviewFinished {
        /// Each repository's change size; none when unread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<Vec<crate::tests_changed::ChangeSize>>,
        /// Files opened by the reviewer; none when unread.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        opened: Option<Vec<String>>,
        /// Milliseconds from the reviewer's round start to its verdict.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        took_ms: Option<u64>,
        /// The issue.
        issue: IssueId,
        /// The round.
        round: u8,
        /// The verdict. A block's points end with the points of the round before
        /// that it keeps open.
        verdict: Verdict,
        /// The plan's checks the reviewer found do not hold, counted from 1 in
        /// the plan's order: each is marked failed and every other check passed.
        /// None marks no check.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<Vec<usize>>,
        /// The points of the round before that this verdict keeps open, counted
        /// from 1 in that round's order: each stays open and every other point of
        /// that round is resolved. None judges no point.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        open: Option<Vec<usize>>,
    },
    /// A review round blocked while the issue's running author held at least
    /// `fresh_at` tokens of context: a fresh author takes the round with the
    /// review's points in its brief.
    AuthorRenewed {
        /// The issue.
        issue: IssueId,
        /// The author that is stopped.
        agent: AgentId,
        /// The tokens in its context at its latest reading.
        tokens: u64,
    },
    /// CI and the plan's checks finished on the current change.
    ChecksFinished {
        /// The issue.
        issue: IssueId,
        /// Whether they passed.
        passed: bool,
        /// The names of the checks that failed on the pull request only.
        #[serde(default)]
        failing: Vec<String>,
        /// The checks that failed on the pull request and on the default
        /// branch's head too, with `filed` empty. A report with these and no
        /// `failing` holds the issue ([`crate::model::MainRed`]).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        on_main: Vec<crate::model::MainRed>,
    },
    /// The checks that held the issue in `repo` pass on the default branch's
    /// head, and the code host was asked to run the pull request's checks
    /// again: the hold in that repository ends.
    MainRecovered {
        /// The issue.
        issue: IssueId,
        /// The repository whose default branch is green again.
        repo: ProjectId,
    },
    /// An agent made a decision.
    DecisionMade {
        /// The decision.
        decision: Decision,
    },
    /// A person overturned a decision.
    DecisionOverturned {
        /// The decision.
        decision: DecisionId,
        /// The option chosen instead, as an index into its options.
        to: usize,
        /// Why. Empty in logs from before overturns had reasons.
        #[serde(default)]
        reason: String,
        /// Who overturned it: `person`.
        #[serde(default)]
        by: String,
    },
    /// A rule was proposed from an overturned decision.
    RuleProposed {
        /// The rule, in state `proposed`.
        rule: Rule,
    },
    /// A person kept or dropped a proposed rule.
    RuleAnswered {
        /// The rule.
        rule: RuleId,
        /// True to keep it, false to drop it.
        keep: bool,
    },
    /// A person put a proposed rule on trial: the next `size` issues `group`
    /// starts get it in their briefs, and are measured against `before`.
    RuleTrialStarted {
        /// The rule.
        rule: RuleId,
        /// The group whose issues the trial takes: the one that started the
        /// rule's issue.
        group: GroupId,
        /// How many merged issues it measures.
        size: u64,
        /// What it is measured by.
        measure: crate::model::Measure,
        /// The issues it is measured against, latest merge first.
        before: Vec<IssueId>,
    },
    /// A rule's trial ended: its issues all merged, and the rule is kept when
    /// the measure did not get worse, else reverted.
    RuleTrialEnded {
        /// The rule.
        rule: RuleId,
        /// The trial's issues the measure was taken over.
        issues: Vec<IssueId>,
        /// What the issues before it came to.
        before: crate::model::Tally,
        /// What the trial's issues came to.
        during: crate::model::Tally,
        /// Whether the rule is kept.
        kept: bool,
    },
    /// A person started an experiment ([`crate::experiment`]): it holds no
    /// members yet, and its start time is the time this is applied at.
    ExperimentStarted {
        /// The experiment.
        experiment: Box<crate::experiment::Experiment>,
    },
    /// An issue joined an experiment, in the arm named: a replay records this
    /// arm and never works it out again.
    ExperimentAssigned {
        /// The experiment.
        experiment: crate::ids::ExperimentId,
        /// The issue.
        issue: IssueId,
        /// Its arm.
        arm: crate::experiment::Arm,
    },
    /// An experiment ended, with every value it was judged by.
    ExperimentEnded {
        /// The experiment.
        experiment: crate::ids::ExperimentId,
        /// How it came out.
        result: Box<crate::experiment::ExperimentResult>,
    },
    /// The change merged: one repository's pull request, or (from older logs, and
    /// when left out) all of them.
    Merged {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        snapshot: Option<Box<crate::history::Record>>,
        /// The commit merged into the default branch.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        /// The issue.
        issue: IssueId,
        /// The repository whose pull request merged.
        #[serde(default)]
        repo: Option<ProjectId>,
    },
    /// A command in an issue worktree finished before review.
    ReviewWorkFinished {
        issue: IssueId,
        repo: ProjectId,
        sequence: u64,
        result: Box<crate::stage_check::ResultOf>,
    },
    /// The result of checking a pull request merged onto the default branch.
    MergeCheckRan {
        #[serde(default)]
        execution: u32,
        #[serde(default)]
        attempt: u32,
        /// The issue.
        issue: IssueId,
        /// The repository checked.
        repo: ProjectId,
        /// The pull request head.
        head: String,
        /// The default branch head used for the merge.
        main: String,
        /// Whether the merge and command succeeded.
        passed: bool,
        /// The last output lines.
        tail: String,
    },
    /// A merge check that was not running gave up its repository while its issue waits.
    MergeCheckReleased {
        issue: IssueId,
        repo: ProjectId,
        execution: u32,
        attempt: u32,
    },
    /// The default branch moved after the merge check passed.
    MainMovedBeforeMerge {
        /// The issue.
        issue: IssueId,
        /// The repository about to merge.
        repo: ProjectId,
        /// The new default branch head.
        main: String,
    },
    /// A project's command after a merge finished.
    AfterMergeRan {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        key: Option<String>,
        /// The project.
        project: ProjectId,
        /// The merged commit.
        commit: String,
        /// Whether the command and its check passed.
        passed: bool,
        /// The last output lines or why it could not run.
        tail: String,
    },
    /// The change deployed. Older logs hold these, from when temet-work
    /// deployed what merged; they change nothing.
    Deployed {
        /// The issue.
        issue: IssueId,
    },
    /// The check after a deploy finished. Older logs hold these; they change
    /// nothing.
    Verified {
        /// The issue.
        issue: IssueId,
        /// Whether it passed.
        passed: bool,
        /// What the check said when it failed.
        #[serde(default)]
        output: String,
    },
    /// A person asked for the issue's deploy or verify to run again. Older logs
    /// hold these; they change nothing.
    Retried {
        /// The issue.
        issue: IssueId,
    },
    TrackerReadAsked {
        project: ProjectId,
    },
    /// A person held the daemon, with `temet-work hold` or by starting it with
    /// `temet-workd --hold`: nothing new starts until a person resumes it
    /// (`crate::World::held`). The time is the log entry's.
    Held,
    /// A person lifted the hold with `temet-work resume`.
    Resumed,
    /// A person ran, resumed, paused or stopped a milestone now
    /// ([`crate::milestone_run::MilestoneRun`]).
    MilestoneRunSet {
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// What was done.
        action: crate::milestone_run::Action,
        /// The stage a run goes up to.
        until: Option<crate::view::StageWord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_stage: Option<String>,
    },
    /// A person paused a project's automatic work: each stage of its issues waits for a person's
    /// start, and nothing else starts on it.
    ProjectPaused {
        /// The project or area.
        project: ProjectId,
    },
    /// A person started a project's automatic work again.
    ProjectStarted {
        /// The project or area.
        project: ProjectId,
    },
    /// A person set an action on a milestone for a time, in place of one set before for it.
    MilestoneActionSet {
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// What is done then.
        action: crate::milestone_run::Action,
        /// The stage a run goes up to.
        until: Option<crate::view::StageWord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_stage: Option<String>,
        /// When, in milliseconds since 1970.
        at_ms: u64,
    },
    /// A person took back the time set for an action on a milestone.
    MilestoneActionCancelled {
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// The action.
        action: crate::milestone_run::Action,
    },
    /// The clock passed the time set for an action on a milestone: the action is done and its
    /// time is gone.
    MilestoneActionDue {
        /// The project or area.
        project: ProjectId,
        /// The milestone.
        milestone: MilestoneId,
        /// What is done.
        action: crate::milestone_run::Action,
        /// The stage a run goes up to.
        until: Option<crate::view::StageWord>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        until_stage: Option<String>,
    },
    /// A project's channel, where its tracker or code host pushes word that
    /// something changed, connected, was lost, or is no longer followed. A
    /// part reports it when its service's state differs from the world's.
    ChannelChanged {
        /// The project.
        project: ProjectId,
        /// The channel's state now.
        channel: Channel,
    },
    /// A move to a named stage and the executions it supersedes.
    StageMoved {
        issue: IssueId,
        change: Box<crate::model::StageMove>,
    },
    MergeIssued {
        issue: IssueId,
        attempt: crate::model::MergeAttempt,
    },
    MergeSettled {
        issue: IssueId,
        attempt: crate::model::MergeAttempt,
    },
    /// How far the close of an issue with its finding has come.
    FindingProgress {
        issue: IssueId,
        closing: crate::finding::Closing,
    },
    /// The tracker closed an issue after it took the finding.
    FindingClosed {
        issue: IssueId,
        plan: u64,
        execution: u32,
    },
    Moved {
        /// The issue.
        issue: IssueId,
        /// The stage it goes to.
        stage: crate::model::Stage,
    },
    /// A person stopped one agent with `temet-work stop AGENT`: no agent starts
    /// on its issue until a person starts the issue again
    /// ([`Event::IssueStartedByPerson`]).
    AgentStoppedByPerson {
        /// The agent.
        agent: AgentId,
    },
    /// A person let agents start again on an issue whose agent a person stopped,
    /// with `temet-work start ISSUE`. The agent that was stopped stays stopped.
    IssueStartedByPerson {
        /// The issue.
        issue: IssueId,
    },
    DiscussionFailed {
        issue: IssueId,
        request: u64,
        stage: String,
        why: String,
    },
    StageStartRequested {
        issue: IssueId,
        request: crate::selection::StageStart,
    },
    SlotRequested {
        slot: crate::capacity::Slot,
        ticket: u64,
    },
    SlotGranted {
        slot: crate::capacity::Slot,
        ticket: Option<u64>,
    },
    SlotReleased {
        slot: crate::capacity::Slot,
        ticket: u64,
    },
    /// The limits and project list of a machine.
    MachineSet {
        machine: MachineId,
        #[serde(flatten)]
        limits: crate::machine::Limits,
    },
    /// A person moved a running refiner, reviewer or arbiter onto `issue` with
    /// `temet-work assign`, from the issue `from`.
    Assigned {
        /// The issue it was moved to.
        issue: IssueId,
        /// The agent.
        agent: AgentId,
        /// The issue it worked on before.
        from: IssueId,
    },
    /// A person took a running agent off `issue` with `temet-work unassign`: its
    /// step commands for it are refused from now on and its session is stopped.
    Unassigned {
        /// The issue it worked on.
        issue: IssueId,
        /// The agent.
        agent: AgentId,
    },
    /// The brief for the issue a person moved `agent` to reached it, after its
    /// turn ended. A moved reviewer's verdict is taken from then on.
    Briefed {
        /// The agent.
        agent: AgentId,
        /// The issue the brief was for.
        issue: IssueId,
    },
    /// The code host reports that the pull request under review conflicts with the
    /// branch it merges into. It goes back to its author at once.
    PullConflicts {
        /// The issue.
        issue: IssueId,
        /// The repository whose pull request conflicts.
        #[serde(default)]
        repo: Option<ProjectId>,
    },
    /// A group short of work began an investigation, to be carried out by
    /// `agent`, its investigator.
    InvestigationStarted {
        /// The group.
        group: GroupId,
        /// The investigator.
        agent: AgentId,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
    },
    /// A person, investigator or refiner filed an issue in a tracker.
    IssueFiled {
        /// Its group.
        group: GroupId,
        /// The filing agent.
        agent: AgentId,
        /// The new issue.
        issue: IssueId,
        /// Its title.
        title: String,
        /// The milestone it was filed in, if any.
        milestone: Option<MilestoneId>,
        /// Each issue it waits for that its tracker did not link it to, with
        /// why; the issue stays filed without the link.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unlinked: Vec<(IssueId, String)>,
        /// Requested labels the tracker could not set.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unlabelled: Vec<String>,
        /// The issue this piece implements.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part_of: Option<IssueId>,
    },
    /// temet-work linked `issue` in its tracker as blocked by `on`, at `at_ms`:
    /// the issue waits for `on` from now on (`crate::World::links_made`).
    DependencyLinked {
        /// The issue that waits.
        issue: IssueId,
        /// The issue it waits for.
        on: IssueId,
        /// When the link was made, in milliseconds since the Unix epoch.
        at_ms: u64,
    },
    /// An investigator said its investigation is done.
    Investigated {
        /// Its group.
        group: GroupId,
        /// The investigator.
        agent: AgentId,
    },
    /// A group's investigation ended: its investigator said it is done, or its
    /// session ended.
    InvestigationEnded {
        /// The group.
        group: GroupId,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
        /// How many issues it filed.
        filed: usize,
    },
    /// A group began an analysis, carried out by `agent`, its analyst.
    AnalysisStarted {
        /// The group.
        group: GroupId,
        /// The analyst.
        agent: AgentId,
        /// What started it.
        trigger: crate::offering::Trigger,
        /// The score group it reads.
        score_group: String,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
    },
    /// An analyst said its analysis is done.
    Analysed {
        /// Its group.
        group: GroupId,
        /// The analyst.
        agent: AgentId,
    },
    /// A group's analysis ended.
    AnalysisEnded {
        /// The group.
        group: GroupId,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
        /// How.
        end: crate::offering::AnalysisEnd,
    },
    /// The daily trend read: each score group's main score over the last 37
    /// days, and which fell below its interval.
    TrendsRead {
        /// The read.
        read: Box<crate::trend::TrendsRead>,
    },
    /// An analyst offered a change.
    Offered {
        /// The offering, as offered.
        offering: Box<crate::offering::Offering>,
    },
    /// The daemon asked for a replay of an offering on a case set.
    OfferingReplayStarted {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The set.
        set: crate::cases::Side,
        /// The run of the daemon that asked.
        run_ms: u64,
        /// Which try, from 1.
        tries: u32,
    },
    /// The daemon asked for the check of an offering's change against the workflow's
    /// stages.
    OfferingCheckStarted {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The run of the daemon that asked.
        run_ms: u64,
        /// Which try, from 1.
        tries: u32,
    },
    /// The check of an offering's stages reported: the conflicts its change adds, each
    /// in a sentence with the path and line of both sides, and the stages it could not read.
    OfferingChecked {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The conflicts the change adds.
        #[serde(default)]
        findings: Vec<String>,
        /// The stages that could not be read, each with why.
        #[serde(default)]
        unread: Vec<String>,
        /// When, in milliseconds since 1970.
        at_ms: u64,
    },
    /// An offering's working-set replay reported.
    OfferingReplayed {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The report.
        report: crate::offering::ReplayReport,
        /// Each working-set case's result.
        #[serde(default)]
        cases: Vec<crate::offering::CaseResult>,
    },
    /// An offering's one holdout replay reported, naming no case.
    OfferingHoldoutReplayed {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The report.
        report: crate::offering::ReplayReport,
    },
    /// An offering's replay was lost: it failed, or ended with no report.
    OfferingReplayLost {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The set.
        set: crate::cases::Side,
        /// Why.
        why: String,
    },
    /// An offering was judged at a gate.
    OfferingJudged {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The gate.
        gate: crate::offering::Gate,
        /// Whether it went on.
        went_on: bool,
        /// Why.
        why: String,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
    },
    /// An offering settled: kept, reverted, lost at its outcome, or stopped at
    /// the holdout's win.
    OfferingSettled {
        /// The offering.
        id: crate::ids::OfferingId,
        /// Where it stands now.
        state: crate::offering::OfferingState,
        /// Why.
        why: String,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
    },
    /// The session store took an offering's lesson.
    OfferingLessonSent {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The session store's id for the lesson.
        lesson: String,
    },
    /// The session store did not take an offering's lesson.
    OfferingLessonFailed {
        /// The offering.
        id: crate::ids::OfferingId,
        /// Why.
        why: String,
    },
    /// A person overturned an offering's step: at the offer, a withdrawal.
    OfferingOverturned {
        /// The offering.
        id: crate::ids::OfferingId,
        /// The gate overturned.
        gate: crate::offering::Gate,
        /// Why.
        reason: String,
        /// Who.
        by: String,
        /// When, in milliseconds since the Unix epoch.
        at_ms: u64,
    },
    IssueBranchesRead {
        issue: IssueId,
        project: ProjectId,
        pulls: Vec<String>,
        linked: Vec<String>,
    },
    /// The code host read the branch of one of an issue's pull requests. Logged
    /// the first time a read finds it, and again only when it changes.
    PullBranch {
        /// The issue.
        issue: IssueId,
        /// The repository.
        repo: ProjectId,
        /// The pull request's number.
        number: String,
        /// Its branch.
        branch: String,
        #[serde(default)]
        from_fork: bool,
    },
    PullReadiness {
        issue: IssueId,
        repo: ProjectId,
        observation: crate::workflow::PullReadiness,
        withdrawn: bool,
    },
    /// The code host read the commit at the head of one of an issue's pull
    /// requests. Logged the first time a read finds it, and again only when it
    /// changes.
    PullHead {
        /// The issue.
        issue: IssueId,
        /// The repository.
        repo: ProjectId,
        /// The pull request's number.
        number: String,
        /// The commit at its head.
        head: String,
    },
    /// A read in review or the merge found that a person closed one of an issue's
    /// pull requests without merging it. It is dropped, and the issue goes back to
    /// its author, who reopens it or opens another and names that with ready.
    PullClosed {
        /// The issue.
        issue: IssueId,
        /// The repository.
        repo: ProjectId,
        /// The closed pull request's number.
        number: String,
    },
    /// The pull request cannot merge as it stands, such as for a conflict with
    /// the target branch, or a change to the project's own configuration that
    /// reached it after the ready.
    MergeRefused {
        /// The issue.
        issue: IssueId,
        /// Why, as the code host or the part that checked the change said it.
        reason: String,
    },
    /// An outside client asked for a write under an id of its own
    /// ([`crate::write`]). The part that holds repositories carries it out.
    WriteAsked {
        /// The client's id.
        id: String,
        /// The repository (`OWNER/NAME`).
        repo: String,
        /// The write.
        write: crate::write::Write,
    },
    WriteAdvanced {
        id: String,
        step: crate::write::Checkpoint,
    },
    InitialWorkflowRefused {
        id: String,
        issue: IssueId,
        why: String,
    },
    /// A write is done.
    WriteDone {
        /// The client's id.
        id: String,
        /// The repository.
        repo: String,
        /// What it made.
        #[serde(flatten)]
        done: crate::write::Written,
    },
    /// An agent, a person or an outside client recorded a note on an issue
    /// (`temet-work note`). The same id is recorded once.
    NoteWritten {
        /// The note.
        note: crate::model::Note,
    },
    /// A write failed and will not be tried again.
    WriteFailed {
        /// The client's id.
        id: String,
        /// The repository.
        repo: String,
        /// The kind of write.
        kind: String,
        /// Why, in a line: the service's own message when it gave one.
        why: String,
        /// The service's HTTP status, when it answered.
        status: Option<u16>,
    },
    /// A person or an outside client set an issue's workflow
    /// (`set_workflow`), replacing the one kept before.
    WorkflowSet {
        /// What is kept now.
        workflow: crate::model::IssueWorkflow,
    },
    /// A saved workflow and the validated names of earlier stages.
    WorkflowRenamed {
        workflow: crate::model::IssueWorkflow,
        renames: std::collections::BTreeMap<String, String>,
    },
    /// A person or an outside client started a step (`start_step`).
    StepStarted {
        /// The step, as started.
        step: crate::model::IssueStep,
    },
    /// One half of the corpus manifest of a step or an agent was read
    /// ([`crate::corpus`]): its files by path, hash and size, never their text.
    /// Applying it marks the texts it names as kept.
    CorpusRead {
        /// What the manifest is of.
        subject: crate::corpus::Subject,
        /// Which half.
        side: crate::corpus::Side,
        /// What the read gave.
        half: crate::corpus::Half,
    },
    /// A person or an outside client changed a step's body (`change_step`).
    StepChanged {
        /// The step, as changed.
        step: crate::model::IssueStep,
    },
    /// A person or an outside client ended a step (`end_step`).
    StepEnded {
        /// The step, as ended.
        step: crate::model::IssueStep,
    },
    /// The daemon ended a step whose lease passed without a renewal.
    StepLost {
        /// The step, as ended, with result `lost`.
        step: crate::model::IssueStep,
    },
    /// The issue's existing steps followed by the work recovered from its earlier events.
    StepsFolded {
        issue: IssueId,
        steps: Vec<crate::model::IssueStep>,
    },
    /// The one-time move brought one machine's steps on an issue in
    /// (`import_steps`); the issue's steps are these, numbered again.
    StepsImported {
        /// The issue.
        issue: IssueId,
        /// Every step of the issue, from 1.
        steps: Vec<crate::model::IssueStep>,
    },
    /// The read of a step's session in the service that captures sessions
    /// came back: the person's corrections, the judge's verdicts and the
    /// lessons it was given.
    StepFeedback {
        /// The issue.
        issue: IssueId,
        /// The step's number.
        step: u32,
        /// What the read found.
        feedback: crate::model::SessionFeedback,
    },
    /// A step's outcome was sent to the service that captures sessions, or
    /// its last try failed. Applying it keeps it on the step, once, and
    /// changes no `version`.
    StepOutcomeSent {
        /// The issue.
        issue: IssueId,
        /// The step's number.
        step: u32,
        /// When, or why it failed.
        sent: crate::model::OutcomeSent,
    },
    /// A person or an outside client set a record (`set_record`).
    RecordSet {
        /// The record, at its new version, with its body.
        record: crate::records::Record,
    },
    /// A person or an outside client removed a record (`remove_record`).
    RecordRemoved {
        /// The project; `""` for the machine's own.
        project: crate::ids::ProjectId,
        /// The record's kind.
        kind: String,
        /// Its key.
        key: String,
        /// The version removed.
        version: u64,
        /// When the daemon removed it, in milliseconds since 1970.
        at_ms: u64,
    },
    /// A person or an outside client kept a text (`keep_text`). The text goes
    /// to the store beside the event, never in it.
    TextKept {
        /// The project; `""` for the machine's own.
        project: crate::ids::ProjectId,
        /// The text's key.
        key: String,
        /// Its new version.
        version: u64,
        /// When the daemon kept it, in milliseconds since 1970.
        at_ms: u64,
    },
    /// A person or an outside client took a project's lease, as a new
    /// holder (`take_lease`).
    LeaseTaken {
        /// The lease, with its holder, its epoch and when it lapses.
        lease: crate::model::ClientLease,
    },
    /// The holder of a lease gave it up (`give_lease`).
    LeaseGiven {
        /// The lease, with no holder and when it was given.
        lease: crate::model::ClientLease,
    },
    /// The daemon ended a lease whose term passed without a renewal.
    LeaseLapsed {
        /// The lease, with no holder and when it lapsed.
        lease: crate::model::ClientLease,
    },
    /// A person asked for a project's eval cases (`temet-work cases build`):
    /// the project is listed again and every unfinished case is tried in a
    /// new pass ([`crate::cases`]).
    CasesAsked {
        /// The project.
        project: ProjectId,
    },
    /// The code host listed the issues of a project that merged pull
    /// requests closed; each one not held yet becomes a case, and so does
    /// each done issue the daemon holds with a merged pull request.
    CasesListed {
        /// The project.
        project: ProjectId,
        /// When it was listed, in milliseconds since 1970.
        at_ms: u64,
        /// The issues listed.
        listed: Vec<crate::cases::Listed>,
    },
    /// A case's pull request, commits and test files were read. Its diff is
    /// kept in the store alone, never in the event.
    CaseFound {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
        /// What was found.
        found: crate::cases::Found,
    },
    /// A case was refused before any run, or could not be read now.
    CaseRefused {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
        /// Why.
        refusal: crate::cases::Refusal,
    },
    /// A case's issue text was read, or could not be. The text is kept in the
    /// store alone, never in the event.
    CaseText {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
        /// Where it came from, or why it could not be read.
        from: Result<crate::cases::TextFrom, String>,
    },
    /// A case's tests ran, or could not, at its base and at its head.
    CaseRan {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
        /// The two runs.
        run: crate::tests_changed::BugRun,
    },
}

/// Names each kind of event, and gives [`Event::KINDS`] and [`Event::kind`]
/// from one list, each kind its variant's name.
macro_rules! kinds {
    ($($variant:ident),* $(,)?) => {
        impl Event {
            /// Every kind of event, by its variant's name, in the order the
            /// type declares them.
            pub const KINDS: &'static [&'static str] = &[$(stringify!($variant)),*];

            /// The event's kind: its variant's name, the tag its serde form
            /// carries. A store keeps it beside the event, so a reader asks for
            /// kinds without reading bodies.
            pub fn kind(&self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => stringify!($variant)),*
                }
            }
        }
    };
}

kinds!(
    TidyProof,
    TidyStarted,
    Tidied,
    TidyFinished,
    IssueBodyObserved,
    SummaryStarted,
    SummarySettled,
    RepositoryObserved,
    RepositoryChanged,
    PersonalSchedulesSet,
    ScheduleChanged,
    FolderAdded,
    FolderClones,
    FolderKept,
    LocalNamed,
    MachineListed,
    IssueHomed,
    FolderPrepared,
    ProjectFileRead,
    FlowFileUnread,
    Landed,
    FolderRemoved,
    WorktreeRemoved,
    WorktreeLeft,
    SwitchBackFinished,
    ProjectRemoved,
    GroupRemoved,
    LogStarted,
    LoopRulesChanged,
    IssueFlowsEnabled,
    AfterMergeStagesEnabled,
    StageModelsKept,
    ProjectAdded,
    AreaDefined,
    SettingSet,
    SettingUnset,
    ProjectCommandsSet,
    GroupCreated,
    IssueSynced,
    MilestoneSynced,
    AgentStarted,
    AgentAccount,
    AgentStage,
    StageEntered,
    SeatReviewRecorded,
    StageTold,
    AccountSet,
    AccountRemoved,
    AgentVariant,
    VariantSet,
    VariantRemoved,
    AgentChanged,
    AgentRefusal,
    AgentUsed,
    AgentNotStarted,
    StoppedAfterReminders,
    LimitReset,
    QuotaProbe,
    QuotaTurnRan,
    PromptRecorded,
    PromptDelivered,
    LaunchPending,
    LaunchSettled,
    NoticeChanged,
    AccountProbe,
    UsageRead,
    AgentResumeAsked,
    AgentByPerson,
    SessionResumed,
    SessionForked,
    SessionNotForked,
    WarmAsked,
    WarmChanged,
    SessionNotResumed,
    SessionFound,
    Continued,
    PlanCompared,
    PlanPublished,
    PlanObserved,
    PlanWritten,
    Refined,
    PullRequestReady,
    StageRunFinished,
    BugTestRan,
    HandoverRead,
    ReviewMetered,
    Told,
    MessageSent,
    QuestionAsked,
    MessageHeard,
    MessageNotHeard,
    ReviewFinished,
    AuthorRenewed,
    ChecksFinished,
    MainRecovered,
    DecisionMade,
    DecisionOverturned,
    RuleProposed,
    RuleAnswered,
    RuleTrialStarted,
    RuleTrialEnded,
    ExperimentStarted,
    ExperimentAssigned,
    ExperimentEnded,
    Merged,
    ReviewWorkFinished,
    MergeCheckRan,
    MergeCheckReleased,
    MainMovedBeforeMerge,
    AfterMergeRan,
    Deployed,
    Verified,
    Retried,
    TrackerReadAsked,
    Held,
    Resumed,
    MilestoneRunSet,
    ProjectPaused,
    ProjectStarted,
    MilestoneActionSet,
    MilestoneActionCancelled,
    MilestoneActionDue,
    ChannelChanged,
    StageMoved,
    MergeIssued,
    MergeSettled,
    FindingProgress,
    FindingClosed,
    Moved,
    AgentStoppedByPerson,
    IssueStartedByPerson,
    DiscussionFailed,
    StageStartRequested,
    SlotRequested,
    SlotGranted,
    SlotReleased,
    MachineSet,
    Assigned,
    Unassigned,
    Briefed,
    PullConflicts,
    InvestigationStarted,
    IssueFiled,
    DependencyLinked,
    Investigated,
    InvestigationEnded,
    AnalysisStarted,
    Analysed,
    AnalysisEnded,
    TrendsRead,
    Offered,
    OfferingReplayStarted,
    OfferingCheckStarted,
    OfferingChecked,
    OfferingReplayed,
    OfferingHoldoutReplayed,
    OfferingReplayLost,
    OfferingJudged,
    OfferingSettled,
    OfferingLessonSent,
    OfferingLessonFailed,
    OfferingOverturned,
    IssueBranchesRead,
    PullBranch,
    PullReadiness,
    PullHead,
    PullClosed,
    MergeRefused,
    WriteAsked,
    WriteAdvanced,
    InitialWorkflowRefused,
    WriteDone,
    NoteWritten,
    WriteFailed,
    WorkflowSet,
    WorkflowRenamed,
    StepStarted,
    CorpusRead,
    StepChanged,
    StepEnded,
    StepLost,
    StepsFolded,
    StepsImported,
    StepFeedback,
    StepOutcomeSent,
    RecordSet,
    RecordRemoved,
    TextKept,
    LeaseTaken,
    LeaseGiven,
    LeaseLapsed,
    CasesAsked,
    CasesListed,
    CaseFound,
    CaseRefused,
    CaseText,
    CaseRan,
);

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The variants serde knows, from the error it gives for one it does not:
    /// it lists every variant the derive saw.
    fn serde_variants() -> Vec<String> {
        let err = serde_json::from_str::<Event>(r#"{"NoSuchKind": null}"#)
            .expect_err("an unknown variant is refused")
            .to_string();
        let list = err
            .split_once("expected one of ")
            .expect("serde names the variants")
            .1;
        list.split(", ")
            .map(|v| {
                v.split('`')
                    .nth(1)
                    .expect("a variant in backticks")
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn every_variant_has_its_own_kind_and_it_is_the_serde_tag() {
        let kinds: Vec<String> = Event::KINDS.iter().map(|k| k.to_string()).collect();
        assert_eq!(
            kinds,
            serde_variants(),
            "KINDS are the serde tags, in order"
        );
        let unique: std::collections::BTreeSet<&str> = Event::KINDS.iter().copied().collect();
        assert_eq!(
            unique.len(),
            Event::KINDS.len(),
            "no two variants share a kind"
        );
    }

    #[test]
    fn an_events_kind_is_the_tag_of_its_serde_form() {
        let unit = serde_json::to_value(Event::Held).unwrap();
        assert_eq!(unit, serde_json::json!(Event::Held.kind()));
        let told = Event::Told {
            issue: IssueId::new("ankh", "12"),
            upto: 0,
        };
        let value = serde_json::to_value(&told).unwrap();
        assert!(value.get(told.kind()).is_some(), "{value}");
    }
}
