//! The edits a person makes to the machine's projects, groups and agents with a command
//! instead of in the machine file, and the view of what the machine file lists.

use serde::{Deserialize, Serialize};

use crate::ids::ProjectId;
use crate::model::{FolderKind, Step};
use crate::world::World;

/// Machine settings that govern admission across projects.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    #[serde(default, alias = "slots")]
    pub sessions: Option<usize>,
    #[serde(default)]
    pub commands: Option<usize>,
    #[serde(default)]
    pub accept: Option<Vec<ProjectId>>,
    #[serde(default)]
    pub disk_free_min: Option<u64>,
}

impl Limits {
    pub fn sessions(sessions: Option<usize>) -> Self {
        Self {
            sessions,
            ..Self::default()
        }
    }
}

/// One edit of the machine's `[[project]]`, `[[group]]` and `[[agent]]` entries. A list
/// that is `Some` replaces the entry's list; `None` leaves it as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "change", rename_all = "snake_case")]
pub enum MachineChange {
    MachineSet {
        id: String,
        key: String,
        value: String,
        #[serde(default, flatten)]
        guard: crate::version::Guard,
    },
    /// Adds a personal schedule.
    ScheduleAdd {
        /// The project it belongs to.
        project: String,
        /// Its name.
        id: String,
        /// Its `[[schedule]]` table, with its project.
        block: String,
    },
    /// Stops working a project.
    ProjectRemove {
        /// The project.
        id: String,
    },
    /// Changes how a project is worked on this machine.
    ProjectSet {
        /// The project.
        id: String,
        /// How many authors at once, or `main`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        authors: Option<String>,
        /// Where its checkout is.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    /// Adds a group.
    GroupAdd {
        /// The new group's id.
        id: String,
        /// Its name as shown; the id when none.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The projects it takes issues from.
        projects: Vec<String>,
        /// The milestones it works through; every issue when empty.
        #[serde(default)]
        milestones: Vec<String>,
        /// The stages it does.
        does: Vec<String>,
        /// The agent its roles run as.
        agent: String,
    },
    /// Removes a group.
    GroupRemove {
        /// The group.
        id: String,
    },
    /// Changes a group.
    GroupSet {
        /// The group.
        id: String,
        /// Its name as shown.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The projects it takes issues from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        projects: Option<Vec<String>>,
        /// The milestones it works through; empty for every issue.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        milestones: Option<Vec<String>>,
        /// The stages it does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        does: Option<Vec<String>>,
        /// The agent its roles run as.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        agent: Option<String>,
    },
    /// Adds an agent.
    AgentAdd {
        /// The new agent's id.
        id: String,
        /// Its runtime.
        runtime: String,
        /// Its model.
        model: String,
        /// Its effort, for a runtime that takes one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
    /// Removes an agent no group names.
    AgentRemove {
        /// The agent.
        id: String,
    },
    /// Changes an agent.
    AgentSet {
        /// The agent.
        id: String,
        /// Its runtime.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        runtime: Option<String>,
        /// Its model.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
        /// Its effort; empty takes the effort away.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        effort: Option<String>,
    },
}

/// The `key=value` words each `set` and `add` takes, by entry.
fn keys(kind: &str, verb: &str) -> &'static [&'static str] {
    match (kind, verb) {
        ("project", "set") => &["authors", "path"],
        ("group", "add" | "set") => &["name", "projects", "milestones", "does", "agent"],
        ("agent", "add" | "set") => &["runtime", "model", "effort"],
        _ => &[],
    }
}

impl MachineChange {
    /// The change `temet-work KIND VERB ID WORDS` asks for, where each word is
    /// `key=value` and a list is comma-separated; an empty value is an empty list.
    pub fn parse(kind: &str, verb: &str, id: &str, words: &[String]) -> Result<Self, String> {
        if (kind, verb) == ("machine", "set") {
            let [key, value] = words else {
                return Err("machine set needs NAME KEY VALUE".into());
            };
            if id.is_empty() {
                return Err("machine set needs a name".into());
            }
            return Ok(Self::MachineSet {
                id: id.into(),
                key: key.clone(),
                value: value.clone(),
                guard: Default::default(),
            });
        }
        let allowed = keys(kind, verb);
        let mut given: Vec<(&str, &str)> = Vec::new();
        for word in words {
            let (key, value) = word
                .split_once('=')
                .ok_or_else(|| format!("{word} is not key=value"))?;
            if !allowed.contains(&key) {
                return Err(if allowed.is_empty() {
                    format!("{kind} {verb} takes no key=value words, not {key}")
                } else {
                    format!("{kind} {verb} takes {}, not {key}", allowed.join(", "))
                });
            }
            if given.iter().any(|(k, _)| *k == key) {
                return Err(format!("{key} is given twice"));
            }
            given.push((key, value));
        }
        let text = |key: &str| {
            given
                .iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| (*v).to_string())
        };
        let list = |key: &str| {
            text(key).map(|v| {
                v.split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
        };
        let needed = |key: &str| text(key).ok_or_else(|| format!("{kind} {verb} needs {key}=..."));
        let id = id.to_string();
        let id_needed = |what: &str| {
            if id.is_empty() {
                Err(format!("{what} needs an id"))
            } else {
                Ok(())
            }
        };
        id_needed(&format!("{kind} {verb}"))?;
        Ok(match (kind, verb) {
            ("project", "remove") => Self::ProjectRemove { id },
            ("project", "set") => {
                let (authors, path) = (text("authors"), text("path"));
                if authors.is_none() && path.is_none() {
                    return Err("project set needs authors=N|main or path=PATH".into());
                }
                Self::ProjectSet { id, authors, path }
            }
            ("group", "add") => Self::GroupAdd {
                id,
                name: text("name"),
                projects: list("projects").ok_or("group add needs projects=...")?,
                milestones: list("milestones").unwrap_or_default(),
                does: list("does").ok_or("group add needs does=...")?,
                agent: needed("agent")?,
            },
            ("group", "remove") => Self::GroupRemove { id },
            ("group", "set") => {
                let change = Self::GroupSet {
                    id,
                    name: text("name"),
                    projects: list("projects"),
                    milestones: list("milestones"),
                    does: list("does"),
                    agent: text("agent"),
                };
                if given.is_empty() {
                    return Err(format!(
                        "group set needs one of {}",
                        keys("group", "set").join(", ")
                    ));
                }
                change
            }
            ("agent", "add") => Self::AgentAdd {
                id,
                runtime: needed("runtime")?,
                model: needed("model")?,
                effort: text("effort").filter(|e| !e.is_empty()),
            },
            ("agent", "remove") => Self::AgentRemove { id },
            ("agent", "set") => {
                if given.is_empty() {
                    return Err("agent set needs runtime=, model= or effort=".into());
                }
                Self::AgentSet {
                    id,
                    runtime: text("runtime"),
                    model: text("model"),
                    effort: text("effort"),
                }
            }
            _ => return Err(format!("there is no {kind} {verb}")),
        })
    }

    /// The command's name as the command line spells it: `group set`.
    pub fn name(&self) -> &'static str {
        match self {
            Self::MachineSet { .. } => "machine set",
            Self::ScheduleAdd { .. } => "schedule add",
            Self::ProjectRemove { .. } => "project remove",
            Self::ProjectSet { .. } => "project set",
            Self::GroupAdd { .. } => "group add",
            Self::GroupRemove { .. } => "group remove",
            Self::GroupSet { .. } => "group set",
            Self::AgentAdd { .. } => "agent add",
            Self::AgentRemove { .. } => "agent remove",
            Self::AgentSet { .. } => "agent set",
        }
    }

    /// The entry it changes: its kind (`project`, `group`, `agent`) and id.
    pub fn target(&self) -> (&'static str, &str) {
        match self {
            Self::MachineSet { id, .. } => ("machine", id),
            Self::ScheduleAdd { id, .. } => ("schedule", id),
            Self::ProjectRemove { id } | Self::ProjectSet { id, .. } => ("project", id),
            Self::GroupAdd { id, .. } | Self::GroupRemove { id } | Self::GroupSet { id, .. } => {
                ("group", id)
            }
            Self::AgentAdd { id, .. } | Self::AgentRemove { id } | Self::AgentSet { id, .. } => {
                ("agent", id)
            }
        }
    }
}

/// An `[[agent]]` the machine file lists, put in the world by the daemon after it applies
/// the file. It is not built from events.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListedAgent {
    /// Its id.
    pub id: String,
    /// Its runtime.
    pub runtime: String,
    /// Its model.
    pub model: String,
    /// Its effort.
    pub effort: Option<String>,
    /// The agent an issue's author steps up to once this one has failed it again.
    pub escalate_to: Option<String>,
}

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

/// A project as this machine works it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineProject {
    /// Its id.
    pub id: String,
    /// How many authors at once, or `main`; empty when this machine has no checkout.
    pub authors: String,
    /// Its checkout on this machine.
    pub path: String,
    /// The groups that take it.
    pub groups: Vec<String>,
}

/// A group as the machine file lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineGroup {
    /// Its id.
    pub id: String,
    /// Its name as shown.
    pub name: String,
    /// The projects it takes issues from.
    pub projects: Vec<String>,
    /// The milestones it works through; every issue when empty.
    pub milestones: Vec<String>,
    /// The stages it does.
    pub does: Vec<String>,
    /// The agent its roles run as; empty when its roles run different ones.
    pub agent: String,
}

/// An agent as the machine file lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineAgent {
    /// Its id.
    pub id: String,
    /// Its runtime.
    pub runtime: String,
    /// Its model.
    pub model: String,
    /// Its effort.
    pub effort: Option<String>,
    /// The agent it steps up to.
    pub escalate_to: Option<String>,
    /// The groups whose roles run as it.
    pub used_by: Vec<String>,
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

/// Whether `id` is a plain name: ASCII letters, digits, `-`, `_` and `.`, starting with a
/// letter or a digit.
fn plain_name(id: &str) -> bool {
    id.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

impl World {
    /// Why the world alone refuses `change`: an id unknown, taken or not a plain name, a
    /// project or agent not listed, an agent still named, or authors that is not a count or
    /// `main`. What the file itself would refuse, `temet-work check` says.
    pub fn machine_refusal(&self, change: &MachineChange) -> Option<String> {
        let own = self.listings.get(self.here()).filter(|_| self.shared());
        let project = |id: &str| match own {
            Some(l) => l.projects.iter().any(|p| p.id.0 == id),
            None => self
                .projects
                .get(&ProjectId::new(id))
                .is_some_and(|p| !p.leaving),
        };
        let group = |id: &str| match own {
            Some(l) => l.groups.iter().any(|g| g.id.0 == id),
            None => self
                .groups
                .get(&crate::ids::GroupId::new(id))
                .is_some_and(|g| !g.leaving),
        };
        let agent = |id: &str| self.listed_agents.iter().any(|a| a.id == id);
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
                let naming: Vec<String> = self
                    .groups
                    .values()
                    .filter(|g| !g.leaving && g.agents.values().any(|a| a.id == *id))
                    .map(|g| format!("group {}", g.id))
                    .chain(
                        self.listed_agents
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
}

#[cfg(test)]
#[path = "machine_tests.rs"]
mod tests;
