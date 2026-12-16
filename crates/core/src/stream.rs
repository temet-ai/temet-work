//! The stream each event belongs to: an issue, a project, or the global
//! stream for what is under neither. A store numbers each stream's events in
//! order, and a daemon writes a stream only while it holds the claim covering it.

use crate::event::Event;
use crate::ids::{IssueId, ProjectId};
use crate::world::World;

/// What an event, or a claim, is about.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
pub enum Stream {
    /// What is under no project: settings, rules, groups, folders, outside
    /// clients' writes, and whether the daemon is held.
    Global,
    /// A project's own events: its tracker, its own file, its milestones and
    /// its channel.
    Project(ProjectId),
    /// One issue's events, and those of the agents that work on it.
    Issue(IssueId),
    /// What only one daemon observes, by the daemon's name: the problems of its own
    /// machine and services. No other daemon takes it over.
    Origin(String),
}

impl Stream {
    /// The kind of stream in one word: `global`, `project`, `issue` or `origin`.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Project(_) => "project",
            Self::Issue(_) => "issue",
            Self::Origin(_) => "origin",
        }
    }

    /// Its key within its kind: empty for the global stream, the project's id,
    /// the issue as `project#key`, or the daemon's name.
    pub fn key(&self) -> String {
        match self {
            Self::Global => String::new(),
            Self::Project(p) => p.to_string(),
            Self::Issue(i) => i.to_string(),
            Self::Origin(daemon) => daemon.clone(),
        }
    }

    /// The stream with `kind` and `key`, as [`Stream::kind`] and
    /// [`Stream::key`] give them. An issue's key is split at its first `#`,
    /// since a project id holds none and an issue's tracker key may.
    pub fn parse(kind: &str, key: &str) -> Option<Self> {
        match kind {
            "global" if key.is_empty() => Some(Self::Global),
            "project" if !key.is_empty() => Some(Self::Project(ProjectId::new(key))),
            "issue" => {
                let (project, number) = key.split_once('#')?;
                (!project.is_empty() && !number.is_empty())
                    .then(|| Self::Issue(IssueId::new(project, number)))
            }
            "origin" => Some(Self::Origin(key.to_string())),
            _ => None,
        }
    }

    /// The stream whose claim covers this one besides its own: an issue's
    /// project. None for a project or the global stream.
    pub fn covered_by(&self) -> Option<Self> {
        match self {
            Self::Issue(i) => Some(Self::Project(i.project.clone())),
            _ => None,
        }
    }
}

impl std::fmt::Display for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Global => f.write_str("global"),
            Self::Project(p) => write!(f, "project {p}"),
            Self::Issue(i) => write!(f, "issue {i}"),
            Self::Origin(daemon) => write!(f, "origin {daemon}"),
        }
    }
}

impl World {
    /// The stream `event` belongs to, read after it is applied: an event that
    /// names only an agent or a decision belongs to that one's issue, found in
    /// this world, and to the global stream when it has none.
    pub fn stream(&self, event: &Event) -> Stream {
        use Event as E;
        let issue = |i: &IssueId| Stream::Issue(i.clone());
        let project = |p: &ProjectId| Stream::Project(p.clone());
        let agent = |a| {
            self.agents
                .get(a)
                .and_then(|x| x.issue.as_ref())
                .map_or(Stream::Global, issue)
        };
        match event {
            E::PromptDelivered { agent: a }
            | E::LaunchPending { agent: a }
            | E::LaunchSettled { agent: a, .. }
            | E::AgentStage { agent: a, .. } => agent(a),
            E::IssueFiled {
                part_of: Some(parent),
                ..
            } => issue(parent),
            E::Tidied { report } => crate::tidy::stream(&report.project),
            E::TidyStarted { .. } | E::TidyFinished { .. } => Stream::Global,
            E::NoticeChanged { owner, .. } => owner.clone(),
            E::PromptRecorded { issue: i, .. }
            | E::TidyProof { issue: i, .. }
            | E::FolderPrepared { issue: i, .. }
            | E::PlanCompared { issue: i, .. }
            | E::PlanPublished { issue: i, .. }
            | E::PlanWritten { issue: i, .. }
            | E::StageEntered { issue: i, .. }
            | E::SeatReviewRecorded { issue: i, .. }
            | E::StageTold { issue: i, .. }
            | E::Refined { issue: i, .. }
            | E::PullRequestReady { issue: i, .. }
            | E::StageRunFinished { issue: i, .. }
            | E::BugTestRan { issue: i, .. }
            | E::HandoverRead { issue: i, .. }
            | E::Told { issue: i, .. }
            | E::ReviewMetered { issue: i, .. }
            | E::MessageHeard { issue: i, .. }
            | E::MessageNotHeard { issue: i, .. }
            | E::ReviewFinished { issue: i, .. }
            | E::AuthorRenewed { issue: i, .. }
            | E::ChecksFinished { issue: i, .. }
            | E::MainRecovered { issue: i, .. }
            | E::ReviewWorkFinished { issue: i, .. }
            | E::MergeCheckRan { issue: i, .. }
            | E::MergeCheckReleased { issue: i, .. }
            | E::MainMovedBeforeMerge { issue: i, .. }
            | E::Merged { issue: i, .. }
            | E::Deployed { issue: i }
            | E::Verified { issue: i, .. }
            | E::Retried { issue: i }
            | E::StageMoved { issue: i, .. }
            | E::MergeIssued { issue: i, .. }
            | E::MergeSettled { issue: i, .. }
            | E::FindingProgress { issue: i, .. }
            | E::FindingClosed { issue: i, .. }
            | E::Moved { issue: i, .. }
            | E::IssueHomed { issue: i, .. }
            | E::DiscussionFailed { issue: i, .. }
            | E::StageStartRequested { issue: i, .. }
            | E::IssueStartedByPerson { issue: i }
            | E::Assigned { issue: i, .. }
            | E::Unassigned { issue: i, .. }
            | E::Briefed { issue: i, .. }
            | E::PullConflicts { issue: i, .. }
            | E::InitialWorkflowRefused { issue: i, .. }
            | E::IssueFiled { issue: i, .. }
            | E::DependencyLinked { issue: i, .. }
            | E::IssueBranchesRead { issue: i, .. }
            | E::PullBranch { issue: i, .. }
            | E::PullReadiness { issue: i, .. }
            | E::PullHead { issue: i, .. }
            | E::PullClosed { issue: i, .. }
            | E::MergeRefused { issue: i, .. } => issue(i),
            E::DecisionMade { decision }
                if matches!(decision.kind, crate::model::DecisionKind::Experiment { .. }) =>
            {
                Stream::Global
            }
            E::DecisionMade { decision } => issue(&decision.issue),
            E::NoteWritten { note } => issue(&note.issue),
            E::MessageSent { message } => issue(&message.issue),
            E::QuestionAsked { issue: i, .. } => issue(i),
            E::WorkflowSet { workflow } | E::WorkflowRenamed { workflow, .. } => {
                issue(&workflow.issue)
            }
            E::StepStarted { step }
            | E::StepChanged { step }
            | E::StepEnded { step }
            | E::StepLost { step } => issue(&step.issue),
            E::StepsFolded { issue: i, .. }
            | E::StepsImported { issue: i, .. }
            | E::StepFeedback { issue: i, .. }
            | E::StepOutcomeSent { issue: i, .. } => issue(i),
            E::CorpusRead { subject, .. } => match subject {
                crate::corpus::Subject::Step { issue: i, .. } => issue(i),
                crate::corpus::Subject::Agent { agent: a } => agent(a),
            },
            E::RecordSet { record } => crate::records::stream_of(&record.project),
            E::RecordRemoved { project: p, .. } | E::TextKept { project: p, .. } => {
                crate::records::stream_of(p)
            }
            E::LeaseTaken { lease } | E::LeaseGiven { lease } | E::LeaseLapsed { lease } => {
                project(&lease.project)
            }
            E::CasesAsked { project: p }
            | E::CasesListed { project: p, .. }
            | E::CaseFound { project: p, .. }
            | E::CaseRefused { project: p, .. }
            | E::CaseText { project: p, .. }
            | E::CaseRan { project: p, .. } => project(p),
            E::DecisionOverturned { decision, .. } => self
                .decisions
                .get(decision)
                .filter(|d| !matches!(d.kind, crate::model::DecisionKind::Experiment { .. }))
                .map_or(Stream::Global, |d| issue(&d.issue)),
            E::MachineListed { machine, .. } => Stream::Origin(machine.0.clone()),
            E::WorktreeRemoved { .. }
            | E::WorktreeLeft { .. }
            | E::SwitchBackFinished { .. }
            | E::UsageRead { .. }
                if self.claims.is_some() && self.several() =>
            {
                self.origin()
            }
            E::SlotRequested { slot, .. } | E::SlotReleased { slot, .. } => slot.owner.clone(),
            E::SlotGranted { .. } => Stream::Global,
            E::AgentStarted { issue: i, .. } => i.as_ref().map_or(Stream::Global, issue),
            E::AgentChanged { agent: a, .. }
            | E::AgentRefusal { agent: a }
            | E::AgentUsed { agent: a, .. }
            | E::AgentNotStarted { agent: a, .. }
            | E::StoppedAfterReminders { agent: a }
            | E::AgentResumeAsked { agent: a, .. }
            | E::AgentByPerson { agent: a }
            | E::SessionResumed { agent: a, .. }
            | E::SessionNotResumed { agent: a, .. }
            | E::SessionForked { agent: a, .. }
            | E::SessionNotForked { agent: a, .. }
            | E::SessionFound { agent: a, .. }
            | E::Continued { agent: a, .. }
            | E::QuotaTurnRan { agent: a }
            | E::AgentStoppedByPerson { agent: a }
            | E::AgentAccount { agent: a, .. }
            | E::AgentVariant { agent: a, .. } => agent(a),
            E::PlanObserved { issue, .. } if self.areas.contains_key(&issue.project) => {
                Stream::Global
            }
            E::RepositoryChanged { change } => project(&change.project),
            E::WarmChanged { session } => project(&session.spec.project),
            E::RepositoryObserved { project: p, .. }
            | E::AfterMergeRan { project: p, .. }
            | E::ProjectFileRead { project: p, .. }
            | E::FlowFileUnread { project: p, .. }
            | E::Landed { project: p, .. }
            | E::ProjectRemoved { project: p }
            | E::ProjectAdded { project: p, .. }
            | E::ProjectCommandsSet { project: p, .. }
            | E::MilestoneSynced { project: p, .. }
            | E::ScheduleChanged { project: p, .. }
            | E::MilestoneRunSet { project: p, .. }
            | E::MilestoneActionSet { project: p, .. }
            | E::MilestoneActionCancelled { project: p, .. }
            | E::MilestoneActionDue { project: p, .. }
            | E::IssueBodyObserved {
                issue: IssueId { project: p, .. },
                ..
            }
            | E::PlanObserved {
                issue: IssueId { project: p, .. },
                ..
            }
            | E::IssueSynced {
                issue: IssueId { project: p, .. },
                ..
            }
            | E::TrackerReadAsked { project: p }
            | E::WarmAsked { project: p, .. }
            | E::ChannelChanged { project: p, .. } => project(p),
            E::SummaryStarted { .. }
            | E::SummarySettled { .. }
            | E::FolderAdded { .. }
            | E::FolderClones { .. }
            | E::FolderKept { .. }
            | E::LocalNamed { .. }
            | E::FolderRemoved { .. }
            | E::WorktreeRemoved { .. }
            | E::WorktreeLeft { .. }
            | E::SwitchBackFinished { .. }
            | E::GroupRemoved { .. }
            | E::LogStarted { .. }
            | E::LoopRulesChanged
            | E::IssueFlowsEnabled
            | E::AfterMergeStagesEnabled
            | E::StageModelsKept
            | E::AreaDefined { .. }
            | E::SettingSet { .. }
            | E::SettingUnset { .. }
            | E::GroupCreated { .. }
            | E::RuleProposed { .. }
            | E::RuleAnswered { .. }
            | E::RuleTrialStarted { .. }
            | E::RuleTrialEnded { .. }
            | E::ExperimentStarted { .. }
            | E::ExperimentAssigned { .. }
            | E::ExperimentEnded { .. }
            | E::Held
            | E::Resumed
            | E::InvestigationStarted { .. }
            | E::Investigated { .. }
            | E::InvestigationEnded { .. }
            | E::AnalysisStarted { .. }
            | E::Analysed { .. }
            | E::AnalysisEnded { .. }
            | E::TrendsRead { .. }
            | E::Offered { .. }
            | E::OfferingReplayStarted { .. }
            | E::OfferingCheckStarted { .. }
            | E::OfferingChecked { .. }
            | E::OfferingReplayed { .. }
            | E::OfferingHoldoutReplayed { .. }
            | E::OfferingReplayLost { .. }
            | E::OfferingJudged { .. }
            | E::OfferingSettled { .. }
            | E::OfferingLessonSent { .. }
            | E::OfferingLessonFailed { .. }
            | E::OfferingOverturned { .. }
            | E::WriteAdvanced { .. }
            | E::WriteAsked { .. }
            | E::WriteDone { .. }
            | E::WriteFailed { .. }
            | E::MachineSet { .. }
            | E::LimitReset { .. }
            | E::QuotaProbe { .. }
            | E::AccountProbe { .. }
            | E::UsageRead { .. }
            | E::AccountSet { .. }
            | E::AccountRemoved { .. }
            | E::VariantSet { .. }
            | E::PersonalSchedulesSet { .. }
            | E::VariantRemoved { .. } => Stream::Global,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{AgentId, GroupId, MachineId};
    use crate::model::{AgentState, Role};

    #[test]
    fn a_streams_kind_and_key_read_back() {
        for s in [
            Stream::Global,
            Stream::Project(ProjectId::new("ankh")),
            Stream::Issue(IssueId::new("ankh", "12")),
            Stream::Issue(IssueId::new("ankh", "nowhere#5")),
            Stream::Origin("omit".into()),
        ] {
            assert_eq!(Stream::parse(s.kind(), &s.key()), Some(s));
        }
        assert_eq!(Stream::parse("issue", "ankh"), None);
        assert_eq!(Stream::parse("global", "ankh"), None);
    }

    #[test]
    fn an_agents_event_belongs_to_its_issue() {
        let mut w = World::default();
        let twelve = IssueId::new("ankh", "12");
        let started = Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new("author-1"),
            group: GroupId::new("watch"),
            role: Role::Author,
            issue: Some(twelve.clone()),
            machine: MachineId::new("local"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        };
        w.apply_at(1, &started);
        let changed = Event::AgentChanged {
            agent: AgentId::new("author-1"),
            state: AgentState::Idle,
            lost: false,
        };
        assert_eq!(w.stream(&started), Stream::Issue(twelve.clone()));
        assert_eq!(w.stream(&changed), Stream::Issue(twelve));
        let stranger = Event::AgentChanged {
            agent: AgentId::new("nobody"),
            state: AgentState::Idle,
            lost: false,
        };
        assert_eq!(w.stream(&stranger), Stream::Global);
        assert_eq!(w.stream(&Event::Held), Stream::Global);
        assert_eq!(
            w.stream(&Event::ChannelChanged {
                project: ProjectId::new("ankh"),
                channel: crate::model::Channel::Off,
            }),
            Stream::Project(ProjectId::new("ankh"))
        );
    }
}
