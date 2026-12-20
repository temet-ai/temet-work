//! What each machine's file lists, kept as one object per machine, and the events
//! that bring the world in line with what all of them list together.

use std::collections::BTreeMap;

use crate::ids::{GroupId, MachineId, MilestoneId, ProjectId};
use crate::machine::Limits;
use crate::model::{AccountFolder, AgentSpec, Area, Folder, FolderKind, Role, Step};
use crate::settings::{Key, Value};
use crate::variants::Variant;

/// What one machine's file lists, with `local` already replaced by the machine's name.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Listing {
    /// When the machine was first listed, in milliseconds since 1970: of two files
    /// that differ, the one listed first is followed.
    #[serde(default)]
    pub since_ms: u64,
    /// Its projects.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ListedProject>,
    /// Its work folders.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<ListedFolder>,
    /// Its areas.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<Area>,
    /// Its groups.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<ListedGroup>,
    /// Its routes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<crate::route::Route>,
    /// The limits of each machine it names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub limits: BTreeMap<MachineId, Limits>,
    /// Its accounts, by name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub accounts: BTreeMap<String, AccountFolder>,
    /// Its variants, by id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variants: BTreeMap<String, Variant>,
    /// Its schedules, by project.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub schedules: crate::schedule::Personal,
    /// Its settings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<(Key, Value)>,
}

/// One project a machine's file lists.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListedProject {
    /// Its id.
    pub id: ProjectId,
    /// The code host that holds its repository.
    pub host: String,
    /// The code host's name for the repository.
    pub name: String,
    /// Whether its automatic work is paused when it is first seen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
}

/// One work folder a machine's file gives.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListedFolder {
    /// Its project.
    pub project: ProjectId,
    /// Its machine.
    pub machine: MachineId,
    /// `main`, or the worktree's number.
    pub slot: String,
    /// Where it is there.
    pub path: String,
    /// What kind it is.
    pub kind: FolderKind,
    /// Whether the daemon clones its checkout when it is missing.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clones: bool,
}

impl ListedFolder {
    pub fn is(&self, f: &Folder) -> bool {
        f.project == self.project
            && f.machine == self.machine
            && f.id.0.rsplit('/').next() == Some(&self.slot)
    }
}

/// One group a machine's file lists.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ListedGroup {
    /// Its id.
    pub id: GroupId,
    /// Its name.
    pub name: String,
    /// The projects it takes issues from.
    pub projects: Vec<ProjectId>,
    /// The areas it takes issues from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub areas: Vec<ProjectId>,
    /// The milestones it works on; empty for all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub milestones: Vec<MilestoneId>,
    /// How many issues it refines at once.
    pub refining_at_once: usize,
    /// Below how many issues in its queue it starts an investigator.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_low: Option<usize>,
    /// Minutes from the end of its last investigation before another may start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub investigate_every: Option<u64>,
    /// The stages it does.
    pub does: Vec<Step>,
    /// The agent each of its roles is started as.
    pub agents: BTreeMap<Role, AgentSpec>,
}
