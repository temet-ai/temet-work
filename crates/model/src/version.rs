//! Versions of shared records and the guards clients send with edits.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Command;
use crate::ids::{IssueId, MilestoneId, ProjectId};
use crate::model::Role;
use crate::settings;
use crate::write::{LabelAction, Write};

/// A version read from one record.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Version {
    /// An issue, run or workflow revision.
    Revision(u64),
    /// A saved list's revision and the tracker repository to read for its members.
    Order { revision: u64, repo: String },
    /// A revision bound to a setting or mirror object.
    Token(String),
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Revision(revision) | Self::Order { revision, .. } => revision.fmt(f),
            Self::Token(token) => token.fmt(f),
        }
    }
}

impl Version {
    /// Reads the argument to a client's explicit expect option.
    pub fn parse(text: &str) -> Self {
        text.parse()
            .map_or_else(|_| Self::Token(text.to_owned()), Self::Revision)
    }
}

/// The client precondition on a mutation.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Guard {
    /// The version read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect: Option<Version>,
    /// Whether to overwrite without comparing versions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub force: bool,
}

impl Guard {
    /// Last-write-wins.
    pub const FORCE: Self = Self {
        expect: None,
        force: true,
    };

    /// Compares the version after the target has been resolved.
    pub fn check(&self, current: Version) -> Result<(), Refusal> {
        match (&self.expect, self.force) {
            (Some(_), true) => Err("expect and force cannot be used together".into()),
            (None, true) => Ok(()),
            (Some(expected), false) if *expected == current => Ok(()),
            (Some(_), false) => Err(Refusal {
                why: "the record changed since it was read".into(),
                current: Some(current),
            }),
            (None, false) => Err("the edit needs the version read in expect, or force".into()),
        }
    }
}

/// A refused precondition, with the current version on conflict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    /// What to tell the sender.
    pub why: String,
    /// The current version when the record changed.
    pub current: Option<Version>,
}

impl From<String> for Refusal {
    fn from(why: String) -> Self {
        Self { why, current: None }
    }
}

impl From<&str> for Refusal {
    fn from(why: &str) -> Self {
        why.to_owned().into()
    }
}

/// The record whose current version a client asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Machine {
        id: String,
    },
    /// A local setting for the role, before inheritance.
    Setting {
        target: settings::Target,
        role: Option<Role>,
        key: String,
    },
    /// An issue.
    Issue {
        issue: IssueId,
    },
    /// The run of a milestone.
    Milestone {
        project: ProjectId,
        milestone: MilestoneId,
    },
    /// The saved milestone list, or one milestone's issue list.
    Order {
        project: ProjectId,
        milestone: Option<u64>,
    },
    /// The workflow held for an issue.
    Workflow {
        issue: IssueId,
    },
    /// A notice that lasts and is not dismissed.
    Notice {
        id: String,
    },
    /// A schedule's definition and whether a person turned it off.
    Schedule {
        project: ProjectId,
        name: String,
    },
    /// A session stage's warm session.
    Warm {
        project: ProjectId,
        stage: String,
    },
}

/// An editable object in a repository.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MirrorObject {
    /// A repository issue, by number.
    Issue(u64),
    /// A milestone, by number.
    Milestone(u64),
    /// A label, by service id.
    Label(u64),
}

impl MirrorObject {
    /// The object a write edits, when it edits an existing object.
    pub fn edited(write: &Write) -> Option<Self> {
        match write {
            Write::Labels { issue, .. }
            | Write::Move { issue, .. }
            | Write::IssueEdit { issue, .. } => Some(Self::Issue(*issue)),
            Write::MilestoneEdit { milestone, .. } => Some(Self::Milestone(*milestone)),
            Write::Label {
                action, label_id, ..
            } => match action {
                LabelAction::Rename | LabelAction::Recolour | LabelAction::Delete => {
                    label_id.map(Self::Label)
                }
                LabelAction::Make => None,
            },
            Write::Milestone { .. }
            | Write::Issue { .. }
            | Write::Merge { .. }
            | Write::Image { .. } => None,
        }
    }
}

/// The normalized repository name and object identity.
pub type MirrorKey = (String, MirrorObject);

/// An object's comparison key after the service resolved its repository.
pub fn mirror_key(repo: &str, object: MirrorObject) -> MirrorKey {
    (repo.to_ascii_lowercase(), object)
}

/// Whether two repository names can name the same service and repository.
pub fn same_repository(left: &str, right: &str) -> bool {
    let (left_service, left_name) = left.split_once(':').unwrap_or(("", left));
    let (right_service, right_name) = right.split_once(':').unwrap_or(("", right));
    left_name.eq_ignore_ascii_case(right_name)
        && (left_service.is_empty() || right_service.is_empty() || left_service == right_service)
}

/// The comparison mark of an editable record in a repository read.
pub fn mirror_mark(value: &serde_json::Value, object: MirrorObject) -> String {
    let fields: &[&str] = match object {
        MirrorObject::Issue(_) => &[
            "title",
            "body",
            "labels",
            "milestone",
            "updated_at",
            "state",
        ],
        MirrorObject::Milestone(_) => &["title", "description", "due_on", "state"],
        MirrorObject::Label(_) => &["name", "color", "description"],
    };
    match token(
        &fields
            .iter()
            .map(|field| &value[*field])
            .collect::<Vec<_>>(),
    ) {
        Version::Token(token) => token,
        Version::Revision(_) | Version::Order { .. } => unreachable!("the hash is a token"),
    }
}

/// A token representing the supplied identity and revision data.
pub fn token(value: &impl Serialize) -> Version {
    let data = serde_json::to_vec(value).expect("serializable version data");
    use std::fmt::Write as _;
    let mut encoded = String::from("v1-");
    for byte in Sha256::digest(data) {
        write!(encoded, "{byte:02x}").expect("writing a string cannot fail");
    }
    Version::Token(encoded)
}

impl Command {
    /// The target whose version should be read before sending this command.
    pub fn version_target(&self) -> Option<Target> {
        match self {
            Self::Schedule { project, verb } => match verb {
                crate::schedule::Verb::Switch { name, .. } => Some(Target::Schedule {
                    project: project.clone(),
                    name: name.clone(),
                }),
                _ => None,
            },
            Self::Machine {
                change: crate::machine::MachineChange::MachineSet { id, .. },
            } => Some(Target::Machine { id: id.clone() }),
            Self::Set {
                target, role, key, ..
            }
            | Self::Unset {
                target, role, key, ..
            } => Some(Target::Setting {
                target: target.clone(),
                role: *role,
                key: key.clone(),
            }),
            Self::DismissNotice { id, .. } => Some(Target::Notice { id: id.clone() }),
            Self::Warm { project, stage, .. } => Some(Target::Warm {
                project: project.clone(),
                stage: stage.clone(),
            }),
            Self::StartStage { issue, .. } | Self::Move { issue, .. } => Some(Target::Issue {
                issue: issue.clone(),
            }),
            Self::Order { project, edit, .. } => Some(Target::Order {
                project: project.clone(),
                milestone: edit.list(),
            }),
            Self::SetWorkflow { issue, .. } | Self::PlanStages { issue, .. } => {
                Some(Target::Workflow {
                    issue: issue.clone(),
                })
            }
            Self::RunMilestone {
                project, milestone, ..
            }
            | Self::PauseMilestone {
                project, milestone, ..
            }
            | Self::ResumeMilestone {
                project, milestone, ..
            }
            | Self::StopMilestone {
                project, milestone, ..
            }
            | Self::CancelMilestoneAt {
                project, milestone, ..
            } => Some(Target::Milestone {
                project: project.clone(),
                milestone: milestone.clone(),
            }),
            Self::ReadRepo { .. }
            | Self::ProjectOf { .. }
            | Self::SearchIssues { .. }
            | Self::Offers { .. }
            | Self::AddProject { .. }
            | Self::Machine { .. }
            | Self::Status
            | Self::View
            | Self::Watch
            | Self::WatchSummary
            | Self::Follow { .. }
            | Self::Unfollow { .. }
            | Self::List { .. }
            | Self::Repo { .. }
            | Self::Pulls { .. }
            | Self::Pull { .. }
            | Self::Write { .. }
            | Self::Functions { .. }
            | Self::Issue { .. }
            | Self::Closed { .. }
            | Self::ClosedMilestone { .. }
            | Self::Screen { .. }
            | Self::Change { .. }
            | Self::Show { .. }
            | Self::Docs { .. }
            | Self::Sessions { .. }
            | Self::Search { .. }
            | Self::Code { .. }
            | Self::Ci { .. }
            | Self::Plan { .. }
            | Self::Ready { .. }
            | Self::Review { .. }
            | Self::Version { .. }
            | Self::Settings { .. }
            | Self::Rule { .. }
            | Self::Arbitrate { .. }
            | Self::Tell { .. }
            | Self::Ask { .. }
            | Self::Answer { .. }
            | Self::Questions { .. }
            | Self::Hear
            | Self::Refusal
            | Self::Heard { .. }
            | Self::Choose { .. }
            | Self::Note { .. }
            | Self::Notes { .. }
            | Self::NotesAsRead { .. }
            | Self::PreviewWorkflow { .. }
            | Self::ApplyWorkflow { .. }
            | Self::Workflow { .. }
            | Self::StartStep { .. }
            | Self::ChangeStep { .. }
            | Self::EndStep { .. }
            | Self::RenewSteps { .. }
            | Self::Steps { .. }
            | Self::Called { .. }
            | Self::Points { .. }
            | Self::ImportSteps { .. }
            | Self::SetRecord { .. }
            | Self::RemoveRecord { .. }
            | Self::Records { .. }
            | Self::KeepText { .. }
            | Self::Text { .. }
            | Self::TakeLease { .. }
            | Self::RenewLease { .. }
            | Self::GiveLease { .. }
            | Self::Leases { .. }
            | Self::Health
            | Self::ReportProblem { .. }
            | Self::Timeline { .. }
            | Self::Changes { .. }
            | Self::Emit { .. }
            | Self::Runs { .. }
            | Self::Merged { .. }
            | Self::Scores { .. }
            | Self::BuildCases { .. }
            | Self::Cases { .. }
            | Self::Decisions { .. }
            | Self::Overturn { .. }
            | Self::Proposal { .. }
            | Self::Trial { .. }
            | Self::ExperimentStart { .. }
            | Self::Experiments
            | Self::Notices { .. }
            | Self::File { .. }
            | Self::Depend { .. }
            | Self::Investigated { .. }
            | Self::Offer { .. }
            | Self::Analysed { .. }
            | Self::Offerings
            | Self::Preview { .. }
            | Self::BriefParts { .. }
            | Self::OverturnOffering { .. }
            | Self::Refine { .. }
            | Self::Tidy { .. }
            | Self::ReadTracker { .. }
            | Self::Hold
            | Self::PauseProject { .. }
            | Self::StartProject { .. }
            | Self::Resume
            | Self::ResumeAgent { .. }
            | Self::Stop { .. }
            | Self::Start { .. }
            | Self::Assign { .. }
            | Self::RunNote { .. }
            | Self::Unassign { .. } => None,
        }
    }

    /// The guard sent by the client, if this command carries one.
    pub fn guard(&self) -> Option<Guard> {
        let guard = match self {
            Self::Machine {
                change: crate::machine::MachineChange::MachineSet { guard, .. },
            }
            | Self::Schedule {
                verb: crate::schedule::Verb::Switch { guard, .. },
                ..
            }
            | Self::Set { guard, .. }
            | Self::Unset { guard, .. }
            | Self::StartStage { guard, .. }
            | Self::Warm { guard, .. }
            | Self::Move { guard, .. }
            | Self::RunMilestone { guard, .. }
            | Self::PauseMilestone { guard, .. }
            | Self::ResumeMilestone { guard, .. }
            | Self::StopMilestone { guard, .. }
            | Self::CancelMilestoneAt { guard, .. }
            | Self::DismissNotice { guard, .. }
            | Self::Write { guard, .. } => guard.clone(),
            Self::PlanStages { expect, .. } | Self::Order { expect, .. } => Guard {
                expect: expect.map(Version::Revision),
                force: false,
            },
            Self::SetWorkflow { expect, force, .. } => Guard {
                expect: expect.map(Version::Revision),
                force: *force,
            },
            _ => return None,
        };
        Some(guard)
    }

    /// Sets the precondition sent with this command.
    pub fn set_guard(&mut self, replacement: Guard) -> Result<(), String> {
        let guard = match self {
            Self::Machine {
                change: crate::machine::MachineChange::MachineSet { guard, .. },
            }
            | Self::Schedule {
                verb: crate::schedule::Verb::Switch { guard, .. },
                ..
            }
            | Self::Set { guard, .. }
            | Self::Unset { guard, .. }
            | Self::StartStage { guard, .. }
            | Self::Warm { guard, .. }
            | Self::Move { guard, .. }
            | Self::RunMilestone { guard, .. }
            | Self::PauseMilestone { guard, .. }
            | Self::ResumeMilestone { guard, .. }
            | Self::StopMilestone { guard, .. }
            | Self::CancelMilestoneAt { guard, .. }
            | Self::DismissNotice { guard, .. }
            | Self::Write { guard, .. } => guard,
            Self::PlanStages { expect, .. } => {
                let (Some(Version::Revision(version)), false) =
                    (replacement.expect, replacement.force)
                else {
                    return Err(
                        "a plan with stages needs the workflow version and cannot force a write"
                            .into(),
                    );
                };
                *expect = Some(version);
                return Ok(());
            }
            Self::Order { expect, .. } => {
                let (Some(Version::Revision(revision)), false) =
                    (replacement.expect, replacement.force)
                else {
                    return Err("order needs the list version it read".into());
                };
                *expect = Some(revision);
                return Ok(());
            }
            Self::SetWorkflow { expect, force, .. } => {
                *expect = match replacement.expect {
                    Some(Version::Revision(value)) => Some(value),
                    Some(_) => return Err("a workflow version is its at_ms".into()),
                    None => None,
                };
                *force = replacement.force;
                return Ok(());
            }
            _ => return Err(format!("{} takes neither expect nor force", self.name())),
        };
        *guard = replacement;
        Ok(())
    }
}
