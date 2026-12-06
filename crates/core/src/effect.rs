//! What the loop asks the daemon to do. The daemon does the I/O and reports
//! back with events.

use crate::eval::{CaseSet, VariantKind};
use crate::ids::{FolderId, GroupId, IssueId, MachineId, ProjectId, VariantId};
use crate::launch::{Launch, Program};
use crate::model::Role;

/// One thing for the daemon to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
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
    /// Start a group's analyst, for the analysis the group began. It holds no
    /// folder and works on no issue ([`crate::World::launch_analyst`]).
    Analyse {
        /// The group.
        group: GroupId,
    },
    /// Run a variant again on a set of cases, away from the loop, and report
    /// the outcome ([`crate::Event::VariantReplayed`],
    /// [`crate::Event::VariantHoldoutReplayed`]) or why it could not
    /// ([`crate::Event::VariantReplayLost`]).
    Replay {
        /// The variant.
        variant: VariantId,
        /// The set of cases.
        set: CaseSet,
        /// The stage it is for.
        stage: crate::model::Step,
        /// What it changes.
        kind: VariantKind,
        /// The daemon run that asks, which the report names.
        run_ms: u64,
    },
    /// Start a live experiment of a variant that won the holdout.
    Experiment {
        /// The variant.
        variant: VariantId,
        /// The stage it is for.
        stage: crate::model::Step,
        /// What it changes.
        kind: VariantKind,
    },
    /// Revert the live experiment of a variant a person withdrew or overturned.
    RevertExperiment {
        /// The variant.
        variant: VariantId,
    },
    /// Send a lesson variant to mike, which keeps it and tests it with its
    /// lesson arms.
    Lesson {
        /// The variant.
        variant: VariantId,
        /// The lesson's text.
        text: String,
    },
    /// Delete the lesson a withdrawn variant became in mike.
    ForgetLesson {
        /// The variant.
        variant: VariantId,
        /// The lesson's id in mike.
        lesson: String,
    },
    /// File an issue in the tracker of `source`, for `agent`, the investigator of
    /// `group`. The part that does it reports the new issue as synced and filed.
    File {
        /// The group.
        group: GroupId,
        /// The investigator.
        agent: crate::ids::AgentId,
        /// The project or area whose tracker it goes in.
        source: crate::ids::ProjectId,
        /// Its title.
        title: String,
        /// Its text.
        body: String,
        /// Its milestone, if any.
        milestone: Option<crate::ids::MilestoneId>,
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
    /// Merge the issue's pull request.
    Merge {
        /// The issue.
        issue: IssueId,
    },
    /// Close the issue in its tracker.
    Close {
        /// The issue.
        issue: IssueId,
    },
    /// Read one issue from its tracker and take it in as the tracker has it,
    /// closed or open: the history a client moves in names an issue this
    /// daemon never took in, such as one closed before it started
    /// ([`crate::World::unread_issue`]).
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
    /// of its role there would start with, after a line saying it was moved
    /// ([`crate::World::moved_brief`]). It goes when the agent's turn ends, and
    /// its arrival is reported as [`crate::Event::Briefed`].
    Brief {
        /// The agent.
        agent: crate::ids::AgentId,
        /// The issue it was moved to.
        issue: IssueId,
    },
    /// Stop an agent's session: its issue was closed while it worked.
    StopAgent {
        /// The agent.
        agent: crate::ids::AgentId,
    },
    /// Make `folder` ready for `issue`'s author, on its machine, away from the
    /// loop: a worktree is made when it is missing, fetched, put at the head of
    /// the default branch, detached, with nothing uncommitted, and set up with
    /// the project's `setup`; a main folder is checked to be clean and on its
    /// default branch, and set up. The part that does it reports
    /// [`crate::Event::FolderPrepared`]; while it cannot, it says why, and the
    /// loop asks again after each batch.
    Prepare {
        /// The issue.
        issue: IssueId,
        /// The folder.
        folder: FolderId,
    },
    /// Switch a main folder back to its default branch, after its issue's pull
    /// request merged or its tracker closed it, when nothing there is
    /// uncommitted, so the next author can start. Nothing else in the folder
    /// changes. Only a folder prepared for that issue is switched back, and only
    /// once its author has ended. The part that does it reports
    /// [`crate::Event::SwitchBackFinished`]; until then the loop asks again
    /// after each batch.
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
    /// Check what an author named ready before it counts: a pull request whose
    /// change adds, edits or removes a file under `.temet-work/` is refused,
    /// since only a person changes a project's configuration. The part that
    /// reads pull requests reports `event`, a [`crate::Event::PullRequestReady`],
    /// when none does.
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
        /// A program run to its end on the agent's machine before its program
        /// starts: the one that marks its folder trusted there, for a folder on
        /// another machine, which first makes the folder for an agent that holds
        /// no work folder. When it fails, the agent does not start.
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
}

impl Effect {
    /// The effect in a few words, for a problem report.
    pub fn describe(&self) -> String {
        match self {
            Self::StartAgent { role, issue, .. } => format!("start a {} on {issue}", role.name()),
            Self::Investigate { group } => format!("start an investigator for {group}"),
            Self::Analyse { group } => format!("start an analyst for {group}"),
            Self::Replay { variant, set, .. } => {
                format!("replay variant {variant} on the {} set", set.name())
            }
            Self::Experiment { variant, .. } => format!("start the experiment of variant {variant}"),
            Self::RevertExperiment { variant } => {
                format!("revert the experiment of variant {variant}")
            }
            Self::Lesson { variant, .. } => format!("send variant {variant}'s lesson to mike"),
            Self::ForgetLesson { variant, .. } => {
                format!("delete variant {variant}'s lesson in mike")
            }
            Self::File { source, title, .. } => format!("file \"{title}\" in {source}"),
            Self::Retitle { issue, .. } => format!("retitle {issue} in its tracker"),
            Self::RequestFix { issue, .. } => format!("send the fixes for {issue} to its author"),
            Self::StartReview { issue, round } => format!("start review round {round} of {issue}"),
            Self::Merge { issue } => format!("merge {issue}"),
            Self::Close { issue } => format!("close {issue} in its tracker"),
            Self::ReadIssue { issue } => format!("read {issue} from its tracker"),
            Self::ReleaseFolder { folder } => format!("release folder {folder}"),
            Self::Run { launch, .. } => format!("run {}", launch.agent),
            Self::StopAgent { agent } => format!("stop {agent}"),
            Self::Brief { agent, issue } => format!("send {agent} its brief for {issue}"),
            Self::Prepare { issue, folder } => format!("prepare {folder} for {issue}"),
            Self::SwitchBack { path, .. } => {
                format!("switch {path} back to its default branch")
            }
            Self::RemoveWorktree { path, .. } => format!("remove the worktree {path}"),
            Self::Notify { notice } => format!("tell of {}", notice.summary()),
            Self::Noted { note } => format!("keep note {} on its session", note.id),
            Self::CheckReady { event } => match event.as_ref() {
                crate::Event::PullRequestReady { issue, .. } => format!("check {issue} is ready"),
                _ => "check a pull request is ready".to_string(),
            },
        }
    }

    /// Whether only the daemon that logged the event it comes from carries it
    /// out: a daemon that follows another's event drops it. One that starts a
    /// replay, an experiment, an analyst, or files or sends something, would
    /// otherwise run twice, once per daemon that hears the event.
    pub fn committer_only(&self) -> bool {
        matches!(
            self,
            Self::Analyse { .. }
                | Self::Replay { .. }
                | Self::Experiment { .. }
                | Self::RevertExperiment { .. }
                | Self::Lesson { .. }
                | Self::ForgetLesson { .. }
                | Self::File { .. }
        )
    }

    /// Whether a part has to do something. A released folder is already free
    /// in the loop's state; nothing outside needs to hear of it.
    pub fn needs_a_part(&self) -> bool {
        !matches!(
            self,
            Self::ReleaseFolder { .. } | Self::Notify { .. } | Self::Noted { .. }
        )
    }
}

/// Whether `key`, a problem's key, describes a switch back or a worktree removal
/// ([`Effect::describe`]).
pub(crate) fn of_folder_work(key: &str) -> bool {
    key.starts_with("remove the worktree ")
        || (key.starts_with("switch ") && key.ends_with(" back to its default branch"))
}
