//! The edits a person makes to the machine's projects, groups and agents with a command
//! instead of in the machine file, and the view of what the machine file lists.

use temet_work_model::machine::plain_name;
pub use temet_work_model::machine::{
    Limits, ListedAgent, MachineAgent, MachineChange, MachineGroup, MachineProject,
};

use crate::ids::ProjectId;
use crate::model::Step;
use crate::world::World;

/// Why the world alone refuses `change`: an id unknown, taken or not a plain name, a
/// project or agent not listed, an agent still named, or authors that is not a count or
/// `main`. What the file itself would refuse, `temet-work check` says.
pub fn machine_refusal(world: &World, change: &MachineChange) -> Option<String> {
    let own = world.listings.get(world.here()).filter(|_| world.shared());
    let project = |id: &str| match own {
        Some(l) => l.projects.iter().any(|p| p.id.0 == id),
        None => world
            .projects
            .get(&ProjectId::new(id))
            .is_some_and(|p| !p.leaving),
    };
    let group = |id: &str| match own {
        Some(l) => l.groups.iter().any(|g| g.id.0 == id),
        None => world
            .groups
            .get(&crate::ids::GroupId::new(id))
            .is_some_and(|g| !g.leaving),
    };
    let agent = |id: &str| world.listed_agents.iter().any(|a| a.id == id);
    let unknown = |what: &str, id: &str| Some(format!("there is no {what} {id}"));
    let taken = |what: &str, id: &str| Some(format!("there is already a {what} {id}"));
    let projects_listed = |ids: &[String]| {
        ids.iter()
            .find(|p| !project(p))
            .map(|p| format!("there is no project {p}"))
    };
    let stages = |ids: &[String]| {
        ids.iter()
            .find_map(|s| Step::parse(s).err().map(|e| format!("does: {e}")))
    };
    let (_, id) = change.target();
    let adds = matches!(
        change,
        MachineChange::GroupAdd { .. } | MachineChange::AgentAdd { .. }
    );
    if adds && !plain_name(id) {
        return Some(format!(
            "{id} is not a plain name: letters, digits, -, _ and ., starting with a letter \
                 or digit"
        ));
    }
    match change {
        MachineChange::ProjectRemove { id } if !project(id) => unknown("project", id),
        MachineChange::ProjectSet { id, authors, path } => {
            if !project(id) {
                return unknown("project", id);
            }
            if let Some(a) = authors
                && let Err(why) = crate::files::Authors::parse(a)
            {
                return Some(why);
            }
            path.as_ref()
                .filter(|p| p.trim().is_empty())
                .map(|_| "path takes the checkout's path".to_string())
        }
        MachineChange::GroupAdd {
            id,
            projects,
            does,
            agent: a,
            ..
        } => {
            if group(id) {
                return taken("group", id);
            }
            projects_listed(projects)
                .or_else(|| stages(does))
                .or_else(|| (!agent(a)).then(|| format!("there is no agent {a}")))
        }
        MachineChange::GroupRemove { id } if !group(id) => unknown("group", id),
        MachineChange::GroupSet {
            id,
            projects,
            does,
            agent: a,
            ..
        } => {
            if !group(id) {
                return unknown("group", id);
            }
            projects
                .as_deref()
                .and_then(projects_listed)
                .or_else(|| does.as_deref().and_then(stages))
                .or_else(|| {
                    a.as_deref()
                        .filter(|a| !agent(a))
                        .map(|a| format!("there is no agent {a}"))
                })
        }
        MachineChange::AgentAdd { id, .. } if agent(id) => taken("agent", id),
        MachineChange::AgentRemove { id } => {
            if !agent(id) {
                return unknown("agent", id);
            }
            let naming: Vec<String> = world
                .groups
                .values()
                .filter(|g| !g.leaving && g.agents.values().any(|a| a.id == *id))
                .map(|g| format!("group {}", g.id))
                .chain(
                    world
                        .listed_agents
                        .iter()
                        .filter(|a| a.escalate_to.as_deref() == Some(id))
                        .map(|a| format!("agent {}", a.id)),
                )
                .collect();
            (!naming.is_empty()).then(|| {
                format!(
                    "agent {id} is still named by {}; change what it names first",
                    naming.join(", ")
                )
            })
        }
        MachineChange::AgentSet { id, .. } if !agent(id) => unknown("agent", id),
        _ => None,
    }
}
