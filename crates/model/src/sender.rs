//! Who sent a request, and whether the daemon takes the sender at its word: an
//! agent by its secret ([`SECRET_VAR`](crate::launch::SECRET_VAR)), of which the log
//! keeps and the core compares only the SHA-256 digest, and a person by `PERSON_VAR`.

use serde::{Deserialize, Serialize};

use crate::command::Command;

/// The SHA-256 digest of an agent's secret, as 64 lowercase hex digits. It can
/// be logged and shown: the secret cannot be had back from it.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Digest(pub String);

impl Digest {
    /// The digest from the hash's 32 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Self {
        use std::fmt::Write;
        let mut hex = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            let _ = write!(hex, "{b:02x}");
        }
        Self(hex)
    }
}

impl Command {
    /// The command's name, as the command line spells it.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ReadRepo { .. } => "read_repo",
            Self::AddProject { .. } => "add_project",
            Self::Machine { .. } => "machine",
            Self::Status => "status",
            Self::View => "view",
            Self::Watch => "watch",
            Self::WatchSummary => "watch_summary",
            Self::Follow { .. } => "follow",
            Self::Unfollow { .. } => "unfollow",
            Self::Health => "health",
            Self::ReportProblem { .. } => "report_problem",
            Self::List { .. } => "list",
            Self::Repo { .. } => "repo",
            Self::Pulls { .. } => "pulls",
            Self::Pull { .. } => "pull",
            Self::Write { .. } => "write",
            Self::Functions { .. } => "functions",
            Self::Issue { .. } => "issue",
            Self::Closed { .. } => "closed",
            Self::ClosedMilestone { .. } => "closed_milestone",
            Self::Screen { .. } => "screen",
            Self::Change { .. } => "change",
            Self::ProjectOf { .. } => "project-of",
            Self::Offers { .. } => "offers",
            Self::Docs { .. } => "docs",
            Self::Sessions { .. } => "sessions",
            Self::Show { .. } => "show",
            Self::Search { .. } | Self::SearchIssues { .. } => "search",
            Self::Code { .. } => "code",
            Self::Ci { .. } => "ci",
            Self::Plan { .. } => "plan",
            Self::PlanStages { .. } => "plan_stages",
            Self::Ready { .. } => "ready",
            Self::Review { .. } => "review",
            Self::Set { .. } => "set",
            Self::Unset { .. } => "unset",
            Self::Settings { .. } => "settings",
            Self::Version { .. } => "version",
            Self::Rule { .. } => "rule",
            Self::Arbitrate { .. } => "arbitrate",
            Self::Choose { .. } => "choose",
            Self::Tell { .. } => "tell",
            Self::Ask { .. } => "ask",
            Self::Answer { .. } => "answer",
            Self::Questions { .. } => "questions",
            Self::Refusal => "refusal",
            Self::Hear => "hear",
            Self::Heard { .. } => "heard",
            Self::RunNote { .. } | Self::Note { .. } => "note",
            Self::Notes { .. } | Self::NotesAsRead { .. } => "notes",
            Self::PreviewWorkflow { .. } => "preview_workflow",
            Self::ApplyWorkflow { .. } => "apply_workflow",
            Self::SetWorkflow { .. } => "set_workflow",
            Self::Workflow { .. } => "workflow",
            Self::StartStep { .. } => "start_step",
            Self::ChangeStep { .. } => "change_step",
            Self::EndStep { .. } => "end_step",
            Self::RenewSteps { .. } => "renew_steps",
            Self::Steps { .. } => "steps",
            Self::Called { .. } => "called",
            Self::Points { .. } => "points",
            Self::ImportSteps { .. } => "import_steps",
            Self::Order { .. } => "order",
            Self::SetRecord { .. } => "set_record",
            Self::RemoveRecord { .. } => "remove_record",
            Self::Records { .. } => "records",
            Self::KeepText { .. } => "keep_text",
            Self::Text { .. } => "text",
            Self::TakeLease { .. } => "take_lease",
            Self::RenewLease { .. } => "renew_lease",
            Self::GiveLease { .. } => "give_lease",
            Self::Leases { .. } => "leases",
            Self::Schedule { .. } => "schedule",
            Self::Changes { .. } => "changes",
            Self::Emit { .. } => "emit",
            Self::Timeline { .. } => "timeline",
            Self::Runs { .. } => "runs",
            Self::Merged { .. } => "merged",
            Self::Scores { .. } => "scores",
            Self::Decisions { .. } => "decisions",
            Self::BuildCases { .. } => "cases build",
            Self::Cases { .. } => "cases",
            Self::Overturn { .. } => "overturn",
            Self::Proposal { .. } => "proposal",
            Self::Trial { .. } => "trial",
            Self::ExperimentStart { .. } => "experiment",
            Self::Experiments => "experiments",
            Self::Notices { .. } => "notices",
            Self::DismissNotice { .. } => "notices dismiss",
            Self::File { .. } => "file",
            Self::Depend { .. } => "depend",
            Self::Investigated { .. } => "investigated",
            Self::Offer { .. } => "offer",
            Self::Analysed { .. } => "analysed",
            Self::Offerings => "offerings",
            Self::Preview { .. } | Self::BriefParts { .. } => "brief",
            Self::OverturnOffering { .. } => "offering overturn",
            Self::Refine { .. } => "refine",
            Self::ReadTracker { .. } => "read-tracker",
            Self::Tidy { .. } => "tidy",
            Self::Hold => "hold",
            Self::Resume => "resume",
            Self::PauseProject { .. } => "pause",
            Self::StartProject { .. } => "start",
            Self::RunMilestone { .. } => "milestone run",
            Self::PauseMilestone { .. } => "milestone pause",
            Self::ResumeMilestone { .. } => "milestone resume",
            Self::StopMilestone { .. } => "milestone stop",
            Self::CancelMilestoneAt { .. } => "milestone cancel",
            Self::Move { .. } => "move",
            Self::ResumeAgent { .. } => "resume_agent",
            Self::Stop { .. } => "stop",
            Self::Start { .. } => "start",
            Self::StartStage { .. } => "start_stage",
            Self::Warm { .. } => "warm",
            Self::Assign { .. } => "assign",
            Self::Unassign { .. } => "unassign",
        }
    }

    /// Whether the command changes anything; `status`, `view`, `issue`, `closed`,
    /// `screen`, `change`, `show`, `search`, `code`, `ci` and `settings` only read.
    pub fn changes(&self) -> bool {
        if let Self::Schedule { verb, .. } = self {
            return verb.changes();
        }
        !matches!(
            self,
            Self::Status
                | Self::View
                | Self::Watch
                | Self::WatchSummary
                | Self::Follow { .. }
                | Self::Unfollow { .. }
                | Self::Health
                | Self::List { .. }
                | Self::Repo { .. }
                | Self::Pulls { .. }
                | Self::Pull { .. }
                | Self::ReadRepo { .. }
                | Self::Functions { .. }
                | Self::Issue { .. }
                | Self::Closed { .. }
                | Self::ClosedMilestone { .. }
                | Self::Screen { .. }
                | Self::Change { .. }
                | Self::ProjectOf { .. }
                | Self::Offers { .. }
                | Self::Docs { .. }
                | Self::Sessions { .. }
                | Self::Show { .. }
                | Self::Search { .. }
                | Self::Code { .. }
                | Self::SearchIssues { .. }
                | Self::Ci { .. }
                | Self::Settings { .. }
                | Self::Version { .. }
                | Self::Hear
                | Self::Notes { .. }
                | Self::NotesAsRead { .. }
                | Self::PreviewWorkflow { .. }
                | Self::Workflow { .. }
                | Self::Steps { .. }
                | Self::Records { .. }
                | Self::Text { .. }
                | Self::Leases { .. }
                | Self::Changes { .. }
                | Self::Timeline { .. }
                | Self::Runs { .. }
                | Self::Merged { .. }
                | Self::Scores { .. }
                | Self::Experiments
                | Self::Notices { .. }
                | Self::Questions { .. }
                | Self::Decisions { .. }
                | Self::Cases { .. }
                | Self::Offerings
                | Self::Preview { .. }
                | Self::Called { .. }
                | Self::Points { .. }
                | Self::BriefParts { .. }
        )
    }

    /// Whether this command needs a person token even for a read.
    pub fn person_only(&self) -> bool {
        if let Self::Schedule { verb, .. } = self {
            return verb.changes();
        }
        matches!(
            self,
            Self::Preview { .. }
                | Self::Docs { .. }
                | Self::Sessions { .. }
                | Self::Show { on: Some(_), .. }
                | Self::StartStage { .. }
                | Self::Warm { .. }
                | Self::Called { .. }
                | Self::Points { .. }
                | Self::ResumeAgent { .. }
                | Self::PreviewWorkflow { .. }
                | Self::ApplyWorkflow { .. }
                | Self::Cases { .. }
                | Self::BuildCases { .. }
                | Self::Emit { .. }
                | Self::Order { .. }
                | Self::Version {
                    target: crate::version::Target::Order { .. }
                }
        )
    }

    /// Whether a part answers the command with what it reads from where code
    /// is kept: `change`, `show`, `search`, `code`, `offers` and `ci` (`crate::Part::read`).
    pub fn reads_code(&self) -> bool {
        matches!(
            self,
            Self::Change { .. }
                | Self::Show { on: None, .. }
                | Self::Docs { .. }
                | Self::Search { .. }
                | Self::Code { .. }
                | Self::Offers { .. }
                | Self::Ci { .. }
        )
    }

    /// Whether a part answers a code, folder, issue, repository or pull request read.
    pub fn read_by_a_part(&self) -> bool {
        self.reads_code()
            || matches!(self, Self::Sessions { .. } | Self::Show { on: Some(_), .. })
            || matches!(
                self,
                Self::Preview { .. }
                    | Self::Called { .. }
                    | Self::Points { .. }
                    | Self::List { .. }
                    | Self::Repo { .. }
                    | Self::Pulls { .. }
                    | Self::Pull { .. }
                    | Self::ClosedMilestone { .. }
                    | Self::ProjectOf { .. }
                    | Self::SearchIssues { .. }
            )
    }
}
