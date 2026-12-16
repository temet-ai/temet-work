//! Where an agent runs: an author's work folders on its machine, the issues
//! waiting for one, a reader's folder and the checkout it shares, and why a ready
//! issue does not start (`docs/settings.md`, `docs/configuration.md`).

use std::collections::BTreeSet;
use std::path::PathBuf;

use crate::ids::{GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::model::{Issue, Stage};

/// A person's checkout of a project on one machine ([`World::checkout_on`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkout {
    /// Where it is on that machine.
    pub path: String,
    /// Whether the daemon clones it when it is missing
    /// ([`crate::model::Folder::clones`]).
    pub clones: bool,
}

/// The checkout a reader's folder is a worktree of ([`World::readers_checkout`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadersCheckout {
    /// The project whose readers' folder it is.
    pub project: ProjectId,
    /// The checkout on the reader's machine.
    pub checkout: Checkout,
    /// Whether another reader runs in the folder now, so it is used as it stands.
    pub in_use: bool,
}

/// What a reader's folder is, which says how the reader reads the code
/// ([`World::readers_folder_on`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ReadersFolder {
    /// An empty folder, or none: the reader reads the code through temet-work's
    /// read commands.
    #[default]
    Empty,
    /// A checkout of a recent head of this project's default branch, shared with
    /// the project's other readers on the machine: the reader reads its files.
    Checkout(ProjectId),
}

/// A ready issue whose author waits for a work folder on the machine its
/// `machine` setting names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Waiting {
    /// The issue.
    pub issue: IssueId,
    /// The machine the setting names for its author.
    pub machine: MachineId,
    /// A repository the author needs a folder of that has none on the machine at
    /// all.
    pub none_in: Option<ProjectId>,
}

/// Why a ready issue would not start once a work folder is free
/// ([`World::start_waits`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StartWait {
    /// The ready issue.
    pub issue: IssueId,
    /// The group that took it.
    pub group: GroupId,
    /// What holds it.
    pub why: Why,
}

/// What holds a ready issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Why {
    /// Its group no longer covers it, and no other group does: the group no
    /// longer lists this.
    OutOfScope(Unlisted),
    /// An issue it depends on, directly or through other open issues in scope.
    On {
        /// The dependency.
        on: IssueId,
        /// The open issues in scope between the two, nearest to the ready issue
        /// first; none when it names `on` itself.
        through: Vec<IssueId>,
        /// Why `on` holds it.
        hold: Hold,
    },
}

/// Why a dependency holds a ready issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Hold {
    /// The world holds no issue by that id: the daemon never synced it, so
    /// nothing says it is done.
    NeverSynced,
    /// It is open and out of the group's scope: in a milestone the group does not
    /// take (`Some`), or in none any group covers (`None`), among them any in a
    /// repository nothing matches.
    OutOfScope(Option<MilestoneId>),
    /// It is open and in scope, at this stage, and is the far end of the walk.
    NotDone(Stage),
}

/// What a group does not list that it would need to for an issue to be in its
/// scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unlisted {
    /// The issue's project.
    Project(ProjectId),
    /// The issue's area, whose tracker holds it.
    Area(ProjectId),
    /// The issue's milestone.
    Milestone(MilestoneId),
    /// Any milestone: the issue has none, and the group names some.
    NoMilestone,
}

/// What a dependency is to the walk of [`World::start_waits`].
pub enum Step<'a> {
    /// It is done and holds nothing.
    Done,
    /// It holds the issue, and the walk goes no further.
    Holds(Hold),
    /// It is open and in scope, and the walk follows its own dependencies.
    Open(&'a Issue),
}

/// Local paths are compared lexically, without requiring the machine to be online.
pub fn absolute(path: &str) -> Option<PathBuf> {
    use std::path::{Component, Path};
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    let mut clean = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                clean.pop();
            }
            Component::CurDir => {}
            _ => clean.push(c.as_os_str()),
        }
    }
    Some(clean)
}

pub fn unique(projects: BTreeSet<ProjectId>) -> Result<Option<ProjectId>, String> {
    if projects.len() > 1 {
        let ids = projects.into_iter().map(|p| p.0).collect::<Vec<_>>();
        return Err(format!(
            "more than one project matches this folder: {}",
            ids.join(", ")
        ));
    }
    Ok(projects.into_iter().next())
}
