//! The edits a person makes to the machine's projects, groups and agents with a command
//! instead of in the machine file, and the view of what the machine file lists.

pub use temet_work_command::machine::machine_refusal;

pub use temet_work_model::machine::{
    Limits, ListedAgent, MachineAgent, MachineChange, MachineGroup, MachineProject,
};

use serde::{Deserialize, Serialize};

#[cfg(test)]
use crate::ids::ProjectId;
use crate::model::FolderKind;
#[cfg(test)]
use crate::model::Step;
use crate::world::World;

/// What the machine file lists, as the Manage view of a front end shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineView {
    /// The projects, by id.
    pub projects: Vec<MachineProject>,
    /// The groups, by id.
    pub groups: Vec<MachineGroup>,
    /// The agents, by id.
    pub agents: Vec<MachineAgent>,
}

impl MachineView {
    /// What `world` holds of the machine's projects, groups and agents.
    pub fn of(world: &World) -> Self {
        let groups: Vec<MachineGroup> = world
            .own_groups()
            .iter()
            .map(|g| {
                let mut agents: Vec<&str> = g.agents.values().map(|a| a.id.as_str()).collect();
                agents.sort_unstable();
                agents.dedup();
                MachineGroup {
                    id: g.id.0.clone(),
                    name: g.name.clone(),
                    projects: g.projects.iter().map(|p| p.0.clone()).collect(),
                    milestones: g.milestones.iter().map(|m| m.0.clone()).collect(),
                    does: g.does.iter().map(|s| s.name().to_string()).collect(),
                    agent: if agents.len() == 1 {
                        agents[0].to_string()
                    } else {
                        String::new()
                    },
                }
            })
            .collect();
        let projects = world
            .projects
            .values()
            .filter(|p| !p.leaving && world.own_project(&p.id))
            .map(|p| {
                let here: Vec<_> = world
                    .folders
                    .values()
                    .filter(|f| f.project == p.id && !f.leaving && world.is_here(&f.machine))
                    .collect();
                let main = here.iter().find(|f| f.kind == FolderKind::Main);
                let (authors, path) = match (main, here.first()) {
                    (Some(f), _) => ("main".to_string(), f.path.clone()),
                    (None, Some(f)) => (
                        here.len().to_string(),
                        match &f.kind {
                            FolderKind::Worktree { checkout } => checkout.clone(),
                            _ => f.path.clone(),
                        },
                    ),
                    (None, None) => (String::new(), String::new()),
                };
                MachineProject {
                    id: p.id.0.clone(),
                    authors,
                    path,
                    groups: groups
                        .iter()
                        .filter(|g| g.projects.contains(&p.id.0))
                        .map(|g| g.id.clone())
                        .collect(),
                }
            })
            .collect();
        let agents = world
            .listed_agents
            .iter()
            .map(|a| MachineAgent {
                id: a.id.clone(),
                runtime: a.runtime.clone(),
                model: a.model.clone(),
                effort: a.effort.clone(),
                escalate_to: a.escalate_to.clone(),
                used_by: groups
                    .iter()
                    .filter(|g| g.agent == a.id)
                    .map(|g| g.id.clone())
                    .collect(),
            })
            .collect();
        Self {
            projects,
            groups,
            agents,
        }
    }
}

#[cfg(test)]
#[path = "machine_tests.rs"]
mod tests;
