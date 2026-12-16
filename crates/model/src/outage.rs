//! Account failures inferred from completed turns. Recovery admits one named
//! issue and role, and no other daemon sharing the account starts a probe.

use std::collections::BTreeSet;

use crate::Effect;
use crate::ids::{AgentId, GroupId, IssueId};
use crate::model::{Agent, Role};

pub const KEY: &str = "failing account ";

/// The one start admitted to test an account after its cooldown.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Probe {
    /// One existing session awaiting a quota recovery turn.
    Agent { agent: AgentId },
    /// A group's analyst.
    Analysis { group: GroupId },
    /// An issue's next agent of this role.
    Issue { issue: IssueId, role: Role },
    /// A group's investigator.
    Investigation { group: GroupId },
}

impl Probe {
    pub fn of(effect: &Effect) -> Option<Self> {
        match effect {
            Effect::Run { launch, .. } => match &launch.brief.issue {
                Some(issue) => Some(Self::Issue {
                    issue: issue.clone(),
                    role: launch.brief.role,
                }),
                None if launch.brief.role == Role::Analyst => Some(Self::Analysis {
                    group: launch.group.clone(),
                }),
                None => Some(Self::Investigation {
                    group: launch.group.clone(),
                }),
            },
            Effect::StartAgent { issue, role, .. } => Some(Self::Issue {
                issue: issue.clone(),
                role: *role,
            }),
            Effect::StartReview { issue, .. } => Some(Self::Issue {
                issue: issue.clone(),
                role: Role::Reviewer,
            }),
            Effect::Analyse { group } => Some(Self::Analysis {
                group: group.clone(),
            }),
            Effect::Investigate { group } => Some(Self::Investigation {
                group: group.clone(),
            }),
            _ => None,
        }
    }

    pub fn matches_launch(&self, launch: &crate::launch::Launch) -> bool {
        match self {
            Self::Agent { .. } => false,
            Self::Issue { issue, role } => {
                launch.brief.issue.as_ref() == Some(issue) && launch.brief.role == *role
            }
            Self::Investigation { group } => {
                launch.group == *group && launch.brief.role == Role::Investigator
            }
            Self::Analysis { group } => {
                launch.group == *group && launch.brief.role == Role::Analyst
            }
        }
    }

    pub fn matches(&self, agent: &Agent) -> bool {
        match self {
            Self::Agent { agent: id } => agent.id == *id,
            Self::Analysis { group } => agent.group == *group && agent.role == Role::Analyst,
            Self::Issue { issue, role } => {
                agent.issue.as_ref() == Some(issue) && agent.role == *role
            }
            Self::Investigation { group } => {
                agent.group == *group && agent.role == Role::Investigator
            }
        }
    }
}

/// Consecutive failed turns and, once failing, the account's recovery attempt.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Health {
    /// Failed turns not on a usage limit, capped at the threshold of three.
    pub failures: u8,
    /// Up to two distinct issues in the streak; investigators add none.
    pub issues: BTreeSet<IssueId>,
    /// The latest failed turn's error line.
    pub line: String,
    /// The next recovery time; present exactly while the account is failing.
    pub retry_ms: Option<u64>,
    /// The start admitted by the global stream after the cooldown.
    pub probe: Option<Probe>,
    /// That probe's agent, once its start is recorded.
    pub agent: Option<AgentId>,
}

/// Whether a Problems key describes an account outage.
pub fn of_outage(key: &str) -> bool {
    key.starts_with(KEY)
}
