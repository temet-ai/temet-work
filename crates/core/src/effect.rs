//! What the loop asks the daemon to do. The daemon does the I/O and reports
//! back with events.

use crate::Event;
use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, ProjectId};
use crate::launch::{Launch, Program};
use crate::model::Role;

/// One thing for the daemon to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Discuss {
        issue: IssueId,
        stage: String,
        role: Role,
        request: u64,
    },
    Tidy {
        project: Option<ProjectId>,
        dry_run: bool,
    },
    Summarize(Box<crate::summary::Request>),
    /// Start a stage's warm session ([`crate::warm`]).
    Warm {
        spec: Box<crate::warm::Spec>,
    },
    RunSchedule {
        project: ProjectId,
        run: Box<crate::schedule::Run>,
    },
    /// Start an agent for a group, on an issue, in a folder when it needs one.
    StartAgent {
        /// The group.
        group: GroupId,
        /// The role.
        role: Role,
        /// The issue.
        issue: IssueId,
        /// The work folder, for an author.
        folder: Option<FolderId>,
    },
    /// Start a group's investigator, for the investigation the group began. It
    /// holds no folder and works on no issue ([`crate::World::launch_investigator`]).
    Investigate {
        /// The group.
        group: GroupId,
    },
    /// Start a group's analyst, for the analysis the group began. It holds no folder
    /// and works on no issue ([`crate::World::launch_analyst`]).
    Analyse {
        /// The group.
        group: GroupId,
    },
    /// Replay an offering's stage on a case set against the control, reported as
    /// [`crate::Event::OfferingReplayed`], [`crate::Event::OfferingHoldoutReplayed`]
    /// or [`crate::Event::OfferingReplayLost`].
    Replay {
        /// The offering.
        offering: crate::ids::OfferingId,
        /// Its project, whose cases are replayed.
        project: ProjectId,
        /// The role the change applies to.
        role: Role,
        /// The stage replayed.
        stage: String,
        /// The set.
        set: crate::cases::Side,
        /// What runs in place of the control, by value.
        change: crate::offering::ReplayChange,
        /// The working-set cases the offering names, which the replay runs
        /// with the rest; none for the holdout.
        cases: Vec<String>,
        /// The most the replay may cost, in cents.
        budget_cents: u64,
        /// The run of the daemon that asked.
        run_ms: u64,
    },
    /// Check an offering's change against the stages of its project's workflow, reported as
    /// [`crate::Event::OfferingChecked`].
    CheckStages {
        /// The offering.
        offering: crate::ids::OfferingId,
        /// Its project, whose stages are read.
        project: ProjectId,
        /// The stage the change applies to.
        stage: String,
        /// The pieces the change makes.
        pieces: Vec<crate::variants::Piece>,
    },
    /// Send an offering's lesson to the session store. The part reports
    /// [`crate::Event::OfferingLessonSent`] or
    /// [`crate::Event::OfferingLessonFailed`].
    Lesson {
        /// The offering.
        offering: crate::ids::OfferingId,
        /// The lesson.
        lesson: crate::offering::NewLesson,
    },
    /// Delete a withdrawn offering's lesson in the session store.
    ForgetLesson {
        /// The offering.
        offering: crate::ids::OfferingId,
        /// The session store's id for the lesson.
        lesson: String,
    },
    /// File an issue in the tracker of `source`, for a person, investigator or refiner.
    /// The part that does it reports the new issue as synced and filed.
    File {
        /// The group.
        group: GroupId,
        /// The filing agent.
        agent: crate::ids::AgentId,
        /// The project or area whose tracker it goes in.
        source: crate::ids::ProjectId,
        /// Its title.
        title: String,
        /// Its text.
        body: String,
        /// Its labels.
        labels: Vec<String>,
        /// Its milestone, if any.
        milestone: Option<crate::ids::MilestoneId>,
        /// The issues it waits for, each linked in the tracker as blocking it
        /// once it is filed.
        depends_on: Vec<IssueId>,
        /// The issue this piece implements.
        part_of: Option<IssueId>,
    },
    ComparePlan {
        issue: IssueId,
        revision: u64,
    },
    PublishPlan {
        issue: IssueId,
    },
    /// Link `issue` in its tracker as blocked by `on`, for a `depend`. The part
    /// that does it reports the issue synced with the link, and the daemon
    /// answers the command when it is done or has failed.
    BlockedBy {
        /// The issue that waits.
        issue: IssueId,
        /// The issue it waits for.
        on: IssueId,
    },
    /// Give an issue a new title in its tracker, for a person's refine. The
    /// daemon carries it out before the refine is logged, and refuses the refine
    /// when it fails.
    Retitle {
        /// The issue.
        issue: IssueId,
        /// Its new title.
        title: String,
    },
    /// Ask this reviewer once to submit the verdict of its current round.
    RequestVerdict {
        /// The step that exceeded its budget.
        read: crate::review_requests::ReviewRead,
    },
    /// Keep the stage message the runner delivered.
    KeepPrompt {
        issue: IssueId,
        agent: AgentId,
        upto: u64,
        prompt: Box<crate::prompt::Prompt>,
    },
    /// Ask the issue's author to fix what the review or the checks found.
    RequestFix {
        /// The issue.
        issue: IssueId,
        /// What to fix.
        points: Vec<String>,
    },
    /// Start review round `round` of the issue's pull request.
    StartReview {
        /// The issue.
        issue: IssueId,
        /// The round, from 1.
        round: u8,
    },
    /// Run a flow command at the checkout held by this step.
    RunStage {
        issue: IssueId,
        step: u32,
    },
    /// Run the plan's bug test of the issue at the merge base and at the head
    /// of review round `round`'s change, in the issue's first work folder, and
    /// report it with [`crate::Event::BugTestRan`].
    RunBugTest {
        /// The issue.
        issue: IssueId,
        /// The round, from 1.
        round: u8,
    },
    /// Read what the author `from`, whom the issue's next author replaces, pushed
    /// and posted since `since_ms`, and report it with [`crate::Event::HandoverRead`];
    /// the new author starts then.
    ReadHandover {
        /// The issue.
        issue: IssueId,
        /// The replaced author.
        from: crate::ids::AgentId,
        /// When it started, in milliseconds since 1970; 0 when not known.
        since_ms: u64,
        /// The pull requests to read.
        asks: Vec<crate::handover::HandoverAsk>,
    },
    /// Run the next worktree command of this submission.
    PrepareReview {
        issue: IssueId,
        repo: ProjectId,
        sequence: u64,
    },
    /// Check the pull request merged onto the default branch.
    RunMergeCheck {
        /// The issue.
        issue: IssueId,
        /// The repository to check.
        repo: ProjectId,
    },
    /// Merge the issue's pull request.
    Merge {
        /// The issue.
        issue: IssueId,
    },
    /// Run the project's pending commands at its merged commit.
    RunAfterMerge {
        /// The project.
        project: ProjectId,
    },
    /// Reopen the issue after a command failed.
    Reopen {
        /// The issue.
        issue: IssueId,
    },
    /// Close the issue in its tracker.
    Close {
        /// The issue.
        issue: IssueId,
    },
    /// Do the next tracker write of an issue that closes with its finding
    /// ([`crate::World::close_owed`]).
    CloseFinding {
        /// The issue.
        issue: IssueId,
    },
    /// Read one issue from its tracker and take it in as the tracker has it,
    /// closed or open ([`crate::World::unread_issue`]).
    ReadIssue {
        /// The issue.
        issue: IssueId,
    },
    /// The folder is free for the next issue.
    ReleaseFolder {
        /// The folder.
        folder: FolderId,
    },
    /// Send a running agent a person moved onto `issue` the brief a fresh agent
    /// of its role there would start with ([`crate::World::moved_brief`]), once
    /// the agent's turn ends.
    Brief {
        /// The agent.
        agent: crate::ids::AgentId,
        /// The issue it was moved to.
        issue: IssueId,
    },
    /// Type message `message` of `issue` (`temet-work tell`) into `agent`'s
    /// terminal once its turn ends, headed with its sender and the command that
    /// answers it ([`crate::brief::told`]).
    Tell {
        /// The agent it is for.
        agent: crate::ids::AgentId,
        /// The issue.
        issue: IssueId,
        /// The message's number on the issue.
        message: u32,
    },
    /// Resume an ended agent through its harness and runner.
    ResumeAgent {
        /// The ended agent.
        agent: AgentId,
        at: Option<String>,
    },
    /// Stop an agent's session.
    StopAgent {
        /// The agent.
        agent: crate::ids::AgentId,
    },
    ReadIssueBranches {
        issue: IssueId,
        project: ProjectId,
    },
    /// Prepare the author's folder and report [`crate::Event::FolderPrepared`].
    Prepare {
        /// The issue.
        issue: IssueId,
        /// The folder.
        folder: FolderId,
    },
    /// Switch a main folder prepared for an issue back to its default branch once the issue is done
    /// and its author has ended, when nothing there is uncommitted. Nothing else in the folder
    /// changes. The part reports [`crate::Event::SwitchBackFinished`].
    SwitchBack {
        /// The machine it is on.
        machine: MachineId,
        /// Where it is.
        path: String,
    },
    /// Remove a worktree the configuration no longer lists, now that no issue
    /// holds it. The part that does it reports [`crate::Event::WorktreeRemoved`];
    /// until then the loop asks again after each batch.
    RemoveWorktree {
        /// The work folder it is.
        folder: FolderId,
        /// The project it is a worktree of.
        project: ProjectId,
        /// The machine it is on.
        machine: MachineId,
        /// The person's checkout it is a worktree of.
        checkout: String,
        /// Where it is.
        path: String,
    },
    /// Remove a project's readers' worktree on a machine once the configuration
    /// lists no checkout of the project there. Asked for once; nothing reports it.
    RemoveReaders {
        /// The project whose readers' folder it is.
        project: ProjectId,
        /// The machine it is on.
        machine: MachineId,
        /// The checkout it is a worktree of.
        checkout: String,
        /// Where it is.
        path: String,
    },
    /// Reads the reviewer's opened files and reports its verdict.
    ReadOpened {
        /// The issue being reviewed.
        issue: IssueId,
        /// The verdict and the events that accompany it.
        events: Vec<Event>,
        /// The reviewer submitting the verdict; none for a person.
        reviewer: Option<AgentId>,
        /// The beginning of this reviewer's round in Unix milliseconds.
        since_ms: Option<u64>,
    },
    CheckWorkflow(Box<crate::workflow::RoleRead>),
    /// Check what an author named ready before it counts: a pull request whose
    /// change touches a file under `.temet-work/` is refused. The part reports
    /// `event`, a [`crate::Event::PullRequestReady`], when none does.
    CheckReady {
        /// The event the author's `ready` leads to.
        event: Box<crate::Event>,
    },
    /// Run an agent's program in a terminal. The part that turns a brief into
    /// a program asks for this; the part that runs terminals carries it out.
    Run {
        /// The agent. Boxed, so the effect stays small.
        launch: Box<Launch>,
        /// The id of the runtime that made its program.
        runtime: String,
        /// Its program.
        program: Program,
        /// A program run to its end on the folder's machine before the agent's program
        /// starts: it makes a reader's folder, marks the folder trusted, or builds a
        /// variant. When it fails, the agent does not start.
        before: Option<Program>,
        /// How to resume the session of a lost agent in its place, when the
        /// launch names one; `program` is the fresh start, run when the resume
        /// is skipped or its check fails.
        resume: Option<Box<crate::launch::ResumeRun>>,
    },
    /// Tell the people the issue's project, or every project, sends notices
    /// to ([`crate::notice`]). A build with no part that delivers them drops it.
    Notify {
        /// What to tell.
        notice: crate::notice::Notice,
    },
    /// A note was recorded in an agent's session: a part that keeps notes on
    /// sessions writes it on that session. A build with no such part drops it.
    Noted {
        /// The note, as the world keeps it, with its session.
        note: Box<crate::model::Note>,
    },
    /// Read the corpus manifest of a step or an agent just started
    /// ([`crate::corpus`]). The harness part answers with the reads of the
    /// two halves, for the runtime's own rules; it starts no agent.
    ReadCorpus {
        /// What the start tells. Boxed, so the effect stays small.
        ask: Box<crate::corpus::Ask>,
    },
    /// Read the config half of a manifest on `machine`, from `dir`, for the
    /// files `rules` take. The part that runs programs on machines answers with
    /// [`crate::Event::CorpusRead`] and the texts to keep.
    ReadConfig {
        /// What the manifest is of.
        subject: crate::corpus::Subject,
        /// The issue's project, whose texts hold the files.
        project: ProjectId,
        /// The machine.
        machine: MachineId,
        /// The config folder.
        dir: crate::corpus::Dir,
        /// The files to list.
        rules: Vec<crate::corpus::Rule>,
    },
    /// Read the work half of a manifest from the project's repository at
    /// `commit`, for the files `rules` take. The part that reads repositories
    /// answers with [`crate::Event::CorpusRead`] and the texts to keep.
    ReadWork {
        /// What the manifest is of.
        subject: crate::corpus::Subject,
        /// The project.
        project: ProjectId,
        /// The commit to read at.
        commit: String,
        /// The files to list.
        rules: Vec<crate::corpus::Rule>,
    },
    /// Keep texts by their keys under `project`: the host puts each in the store with the next
    /// batch, at version 1. A part sends only the texts whose key has no mark
    /// ([`crate::corpus::unkept`]). It prints keys, not texts.
    KeepTexts {
        /// The project.
        project: ProjectId,
        /// The texts, by key.
        texts: crate::corpus::Texts,
    },
    /// List the issues of a project that merged pull requests closed, since
    /// `since_ms` when given, and report them with
    /// [`crate::Event::CasesListed`].
    ListCases {
        /// The project.
        project: ProjectId,
        /// List only issues changed since this, in milliseconds since 1970.
        since_ms: Option<u64>,
    },
    /// Read a case's merged pull request, its commits, diff and test files, and report
    /// [`crate::Event::CaseFound`] with [`Effect::KeepCaseBody`] for the diff, or
    /// [`crate::Event::CaseRefused`].
    FindCase {
        /// The project.
        project: ProjectId,
        /// The case's key: the issue's.
        key: String,
        /// The pull request the listing or the daemon named.
        pull: Option<String>,
    },
    /// Read a case's issue text as it stood at `at_ms`, and report
    /// [`crate::Event::CaseText`] with [`Effect::KeepCaseBody`] for the text.
    ReadCaseText {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
        /// When its pull request merged, in milliseconds since 1970; 0 when not
        /// known.
        at_ms: u64,
    },
    /// Run a case's tests at its base and at its head in the project's case
    /// worktree, and report [`crate::Event::CaseRan`].
    RunCase {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
    },
    /// Keep a case's diff or text in the store: the host puts it with the next
    /// batch. Neither is ever in an event or the world.
    KeepCaseBody {
        /// The project.
        project: ProjectId,
        /// The case's key.
        key: String,
        /// The merged diff, when read.
        diff: Option<String>,
        /// The issue's text, when read.
        text: Option<String>,
    },
}

impl Effect {
    pub(crate) fn discussion_request(&self) -> Option<(IssueId, u64)> {
        match self {
            Self::Discuss { issue, request, .. } => Some((issue.clone(), *request)),
            Self::Run { launch, .. } if launch.discussion.is_some() => {
                Some((launch.brief.issue.clone()?, launch.discussion?))
            }
            _ => None,
        }
    }

    /// Whether only the daemon that logged the event it came from carries it
    /// out: an analyst's start, a replay, a lesson and an offering's filing,
    /// each of which a daemon that follows the event must not repeat.
    pub fn committer_only(&self) -> bool {
        matches!(
            self,
            Self::Summarize(_)
                | Self::Discuss { .. }
                | Self::RunSchedule { .. }
                | Self::Analyse { .. }
                | Self::Replay { .. }
                | Self::RequestVerdict { .. }
                | Self::Lesson { .. }
                | Self::ForgetLesson { .. }
                | Self::File { .. }
        )
    }

    /// The effect in a few words, for a problem report.
    pub fn describe(&self) -> String {
        match self {
            Self::Summarize(request) => format!("summarize {}", request.reservation.issue),
            Self::RunSchedule { project, run } => {
                format!("run schedule {} for {project}", run.name)
            }
            Self::Warm { spec } => format!("warm {} of {}", spec.stage, spec.project),
            Self::StartAgent { role, issue, .. } => format!("start a {} on {issue}", role.name()),
            Self::Investigate { group } => format!("start an investigator for {group}"),
            Self::Analyse { group } => format!("start an analyst for {group}"),
            Self::Replay { offering, set, .. } => {
                format!("replay offering {} on the {}", offering.0, set.word())
            }
            Self::CheckStages { offering, .. } => {
                format!(
                    "check offering {} against the workflow's stages",
                    offering.0
                )
            }
            Self::Lesson { offering, .. } => {
                format!("send offering {}'s lesson to the session store", offering.0)
            }
            Self::ForgetLesson { offering, .. } => {
                format!(
                    "delete offering {}'s lesson in the session store",
                    offering.0
                )
            }
            Self::File { source, title, .. } => format!("file \"{title}\" in {source}"),
            Self::Retitle { issue, .. } => format!("retitle {issue} in its tracker"),
            Self::ComparePlan { issue, revision } => format!("compare plan {revision} of {issue}"),
            Self::PublishPlan { issue } => format!("publish the plan of {issue}"),
            Self::BlockedBy { issue, on } => {
                format!("link {issue} as blocked by {on} in its tracker")
            }
            Self::RequestVerdict { read } => format!(
                "ask {} for a verdict on {} in round {}",
                read.agent, read.issue, read.round
            ),
            Self::KeepPrompt { agent, .. } => format!("keep prompt for {agent}"),
            Self::RequestFix { issue, .. } => format!("send the fixes for {issue} to its author"),
            Self::StartReview { issue, round } => format!("start review round {round} of {issue}"),
            Self::RunStage { issue, step } => format!("run command step {step} of {issue}"),
            Self::RunBugTest { issue, .. } => format!("run the bug test of {issue}"),
            Self::ReadHandover { issue, from, .. } => {
                format!("read what {from} left on the pull requests of {issue}")
            }
            Self::Merge { issue } => format!("merge {issue}"),
            Self::PrepareReview { issue, repo, .. } => {
                format!("prepare {issue} for review in {repo}")
            }
            Self::RunMergeCheck { issue, repo } => {
                format!("check {issue} before merging in {repo}")
            }
            Self::Tidy { project, dry_run } => crate::tidy::describe(project, *dry_run),
            Self::RunAfterMerge { project } => format!("run after merge of {project}"),
            Self::Reopen { issue } => format!("reopen {issue} in its tracker"),
            Self::Close { issue } => format!("close {issue} in its tracker"),
            Self::CloseFinding { issue } => format!("close {issue} with its finding"),
            Self::ReadIssue { issue } => format!("read {issue} from its tracker"),
            Self::ReleaseFolder { folder } => format!("release folder {folder}"),
            Self::Discuss { issue, stage, .. } => format!("discuss {issue} at {stage}"),
            Self::Run { launch, .. } if launch.discussion.is_some() => format!(
                "discuss {} at {}",
                launch.brief.issue.as_ref().unwrap(),
                launch.stage.as_ref().unwrap()
            ),
            Self::Run { launch, .. } => format!("run {}", launch.agent),
            Self::ResumeAgent { agent, .. } => format!("resume {agent}"),
            Self::StopAgent { agent } => format!("stop {agent}"),
            Self::Brief { agent, issue } => format!("send {agent} its brief for {issue}"),
            Self::Tell {
                agent,
                issue,
                message,
            } => format!("send {agent} message {message} of {issue}"),
            Self::ReadIssueBranches { issue, project } => {
                format!("read branches of {issue} in {project}")
            }
            Self::Prepare { issue, folder } => format!("prepare {folder} for {issue}"),
            Self::SwitchBack { path, .. } => {
                format!("switch {path} back to its default branch")
            }
            Self::RemoveWorktree { path, .. } | Self::RemoveReaders { path, .. } => {
                format!("remove the worktree {path}")
            }
            Self::Notify { notice } => format!("tell of {}", notice.summary()),
            Self::Noted { note } => format!("keep note {} on its session", note.id),
            Self::ReadCorpus { ask } => format!("read the corpus of {}", ask.subject.name()),
            Self::ReadConfig {
                subject, machine, ..
            } => format!("read the config folder of {} on {machine}", subject.name()),
            Self::ReadWork { subject, .. } => {
                format!("read the work files of {}", subject.name())
            }
            Self::KeepTexts { texts, .. } => format!("keep {} texts", texts.0.len()),
            Self::ListCases { project, .. } => format!("list the merged issues of {project}"),
            Self::FindCase { project, key, .. } => format!("read case {key} of {project}"),
            Self::ReadCaseText { project, key, .. } => {
                format!("read the text of case {key} of {project}")
            }
            Self::RunCase { project, key } => format!("run the tests of case {key} of {project}"),
            Self::KeepCaseBody { project, key, .. } => format!("keep case {key} of {project}"),
            Self::ReadOpened { issue, .. } => {
                format!("read the files {issue}'s reviewer opened")
            }
            Self::CheckWorkflow(read) => format!("read workflow agents for {}", read.issue),
            Self::CheckReady { event } => match event.as_ref() {
                crate::Event::PullRequestReady { issue, .. } => format!("check {issue} is ready"),
                _ => "check a pull request is ready".to_string(),
            },
        }
    }

    /// Whether a part has to do something. A released folder is already free
    /// in the loop's state; nothing outside needs to hear of it.
    pub fn needs_a_part(&self) -> bool {
        !matches!(
            self,
            Self::ReleaseFolder { .. }
                | Self::Notify { .. }
                | Self::Noted { .. }
                | Self::KeepTexts { .. }
                | Self::KeepCaseBody { .. }
                | Self::ReadCorpus { .. }
                | Self::ReadConfig { .. }
                | Self::ReadWork { .. }
        )
    }
}

/// Whether `key`, a problem's key, describes work on a checkout or worktree
/// ([`Effect::describe`]).
pub(crate) fn of_folder_work(key: &str) -> bool {
    (key.starts_with("prepare ") && key.contains(" for review in "))
        || key.starts_with("run command step ")
        || key.starts_with("remove the worktree ")
        || (key.starts_with("check ") && key.contains(" before merging in "))
        || (key.starts_with("switch ") && key.ends_with(" back to its default branch"))
}
