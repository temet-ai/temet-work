//! This daemon's own machine among the machines of the world: its name, the
//! machines it looks after, and which machine works an issue when several
//! machines' files list its project ([`crate::listing`]).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use crate::ids::{GroupId, IssueId, MachineId, ProjectId};
use crate::model::{AgentState, Folder, Group, Issue, Stage};
use crate::world::{LOCAL, World};
use crate::{Event, Stream};

static UNNAMED: LazyLock<MachineId> = LazyLock::new(|| MachineId::new(LOCAL));

/// How a daemon runs a program on each machine, taken from its world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    here: MachineId,
    /// Whether `local` is this daemon's machine too.
    local: bool,
    /// The machines it looks after besides its own; none when it looks after all.
    others: Option<BTreeSet<MachineId>>,
}

impl Default for Reach {
    fn default() -> Self {
        Self {
            here: UNNAMED.clone(),
            local: true,
            others: None,
        }
    }
}

impl Reach {
    /// The host to run on for `machine`: none for this daemon's own machine, an
    /// error for a machine this daemon does not look after.
    pub fn host(&self, machine: &MachineId) -> Result<Option<String>, String> {
        let local = machine.0 == LOCAL;
        if machine == &self.here || (local && self.local) {
            return Ok(None);
        }
        match &self.others {
            Some(others) if !others.contains(machine) => {}
            _ if local => {}
            _ => return Ok(Some(machine.0.clone())),
        }
        Err(format!(
            "{machine} is not a machine {} looks after",
            self.here
        ))
    }

    /// ` on MACHINE` for another machine, and nothing for this one.
    pub fn place(&self, machine: &MachineId) -> String {
        if machine == &self.here || machine.0 == LOCAL {
            String::new()
        } else {
            format!(" on {machine}")
        }
    }
}

impl World {
    /// This daemon's own machine: the name the host gave it, else `local`.
    pub fn here(&self) -> &MachineId {
        self.here.as_ref().unwrap_or(&UNNAMED)
    }

    /// Whether `machine` is this daemon's own, by its name or as `local`.
    pub fn is_here(&self, machine: &MachineId) -> bool {
        machine == self.here() || machine.0 == LOCAL
    }

    /// The machine a setting or a stage file's `on` names: `local` is this one.
    pub fn on<'a>(&'a self, machine: &'a MachineId) -> &'a MachineId {
        if machine.0 == LOCAL {
            self.here()
        } else {
            machine
        }
    }

    /// Whether more than one machine's file is in the world.
    pub fn several(&self) -> bool {
        self.listings.len() > 1
    }

    /// Whether the file of a machine other than this one is in the world.
    pub fn shared(&self) -> bool {
        self.listings.keys().any(|m| m != self.here())
    }

    /// Whether `local` is this daemon's machine: it has no other name, or the
    /// world's own `local` has been given one ([`Event::LocalNamed`]).
    fn local_is_here(&self) -> bool {
        self.here.is_none() || self.counters.local.is_some()
    }

    /// The machine whose file listed `folder`.
    pub fn keeper<'a>(&self, folder: &'a Folder) -> &'a MachineId {
        folder.keeper.as_ref().unwrap_or(&folder.machine)
    }

    /// Whether this daemon looks after `folder`: its machine's file listed it, or no
    /// other machine's file is in the world.
    pub fn keeps(&self, folder: &Folder) -> bool {
        if folder.machine.0 == LOCAL {
            return self.here.is_none();
        }
        !self.shared() || self.keeper(folder) == self.here()
    }

    /// The machine whose daemon looks after `machine`: itself when it has a file in
    /// the world, else the keeper of a folder there.
    fn minder<'a>(&'a self, machine: &'a MachineId) -> Option<&'a MachineId> {
        if self.listings.contains_key(machine) {
            return Some(machine);
        }
        self.folders
            .values()
            .find(|f| &f.machine == machine)
            .map(|f| self.keeper(f))
            .filter(|m| self.listings.contains_key(*m))
    }

    /// Whether this daemon looks after `machine`: its own, or one with a folder it
    /// keeps, a leaving one too; every machine while no other machine's file is in
    /// the world.
    pub fn reaches(&self, machine: &MachineId) -> bool {
        if machine.0 == LOCAL {
            return self.local_is_here();
        }
        machine == self.here()
            || !self.shared()
            || self
                .folders
                .values()
                .any(|f| &f.machine == machine && self.keeps(f))
    }

    /// What [`World::reaches`] says of every machine, for work away from the world.
    pub fn reached(&self) -> Reach {
        Reach {
            here: self.here().clone(),
            local: self.local_is_here(),
            others: self.shared().then(|| {
                self.folders
                    .values()
                    .filter(|f| self.keeps(f))
                    .map(|f| f.machine.clone())
                    .collect()
            }),
        }
    }

    /// Whether this daemon does the upkeep of a folder of `project` on `machine`,
    /// kept by `keeper` when that is known. A machine nobody looks after is the
    /// project holder's.
    pub(crate) fn minds(
        &self,
        project: Option<&ProjectId>,
        machine: &MachineId,
        keeper: Option<&MachineId>,
    ) -> bool {
        let holder =
            || self.decides(&project.map_or(Stream::Global, |p| Stream::Project(p.clone())));
        if !self.shared() {
            return holder();
        }
        let keeper = keeper.filter(|m| self.listings.contains_key(*m));
        match keeper.or_else(|| self.minder(machine)) {
            Some(keeper) => {
                keeper == self.here() && self.claims.as_ref().is_none_or(|c| c.paused.is_none())
            }
            None => holder(),
        }
    }

    /// The machines whose files list a folder of every one of `repos`.
    pub(crate) fn keepers(&self, repos: &[ProjectId]) -> BTreeSet<MachineId> {
        let of = |repo: &ProjectId| -> BTreeSet<MachineId> {
            self.folders
                .values()
                .filter(|f| &f.project == repo && !f.leaving)
                .map(|f| self.keeper(f).clone())
                .filter(|m| self.listings.contains_key(m))
                .collect()
        };
        let mut repos = repos.iter();
        let Some(first) = repos.next() else {
            return BTreeSet::new();
        };
        repos.fold(of(first), |kept, repo| {
            kept.intersection(&of(repo)).cloned().collect()
        })
    }

    /// The machine `issue` is worked from, when the stored files say: the home its
    /// claimant gave it, else the only machine with a checkout of its repositories.
    pub fn home_of(&self, issue: &Issue) -> Option<MachineId> {
        if !self.several() {
            return None;
        }
        issue.home.clone().or_else(|| {
            let mut keepers = self.keepers(&self.repos_of(issue)).into_iter();
            keepers.next().filter(|_| keepers.next().is_none())
        })
    }

    /// Whether `issue` waits for the daemon that claims it to say where it is worked:
    /// more than one machine has its repositories.
    pub(crate) fn awaits_home(&self, issue: &Issue) -> bool {
        self.several() && issue.home.is_none() && self.keepers(&self.repos_of(issue)).len() > 1
    }

    /// The only machine whose file is in the world; none when there are more, or none.
    fn only_listed(&self) -> Option<&MachineId> {
        let mut names = self.listings.keys();
        names.next().filter(|_| names.next().is_none())
    }

    /// The machine the readers and commands of `issue` run on when nothing names one:
    /// its home, else the only machine listed, else this one.
    pub(crate) fn issue_machine(&self, issue: &Issue) -> MachineId {
        self.home_of(issue)
            .or_else(|| self.only_listed().cloned())
            .unwrap_or_else(|| self.here().clone())
    }

    /// The machine a step of `issue` with no agent is kept under, from stored files
    /// alone: the issue's home, else the only machine listed, else the first named.
    pub(crate) fn step_machine(&self, issue: &IssueId) -> MachineId {
        self.issues
            .get(issue)
            .and_then(|i| self.home_of(i))
            .or_else(|| self.only_listed().cloned())
            .or_else(|| self.counters.local.clone())
            .unwrap_or_else(|| UNNAMED.clone())
    }

    /// Whether `folder` may hold the author of `issue`: its keeper is the issue's home.
    pub(crate) fn at_home(&self, issue: &Issue, folder: &Folder) -> bool {
        self.home_of(issue)
            .is_none_or(|home| self.keeper(folder) == &home)
    }

    /// Whether the file of the machine `issue` is worked from lists `group` for it.
    pub(crate) fn serves(&self, group: &Group, issue: &Issue) -> bool {
        self.home_of(issue)
            .is_none_or(|home| self.lists_for(&home, &group.id, issue))
    }

    /// Whether `machine`'s file lists `group` with the project or an area of `issue`.
    fn lists_for(&self, machine: &MachineId, group: &GroupId, issue: &Issue) -> bool {
        self.own_group(machine, group)
            .is_some_and(|g| self.unlisted(&g, issue).is_none())
    }

    /// Group `id` with only what `machine`'s file gives it.
    fn own_group(&self, machine: &MachineId, id: &GroupId) -> Option<Group> {
        let listed = self
            .listings
            .get(machine)?
            .groups
            .iter()
            .find(|g| &g.id == id)?;
        let mut group = self.groups.get(id)?.clone();
        group.projects.clone_from(&listed.projects);
        group.areas.clone_from(&listed.areas);
        group.milestones.clone_from(&listed.milestones);
        Some(group)
    }

    /// The groups this machine's file lists, with what it gives each; every group
    /// while no other machine's file is in the world.
    pub fn own_groups(&self) -> Vec<Group> {
        self.groups
            .values()
            .filter(|g| !g.leaving)
            .filter_map(|g| {
                if self.shared() {
                    self.own_group(self.here(), &g.id)
                } else {
                    Some(g.clone())
                }
            })
            .collect()
    }

    /// Whether this machine's file lists `project`; any project while no other
    /// machine's file is in the world.
    pub fn own_project(&self, project: &ProjectId) -> bool {
        !self.shared()
            || self
                .listings
                .get(self.here())
                .is_some_and(|l| l.projects.iter().any(|p| &p.id == project))
    }

    /// Whether this daemon's file lists `group`, so its investigations and analyses
    /// start here; any group while no other machine's file is in the world.
    pub(crate) fn own_list_has(&self, group: &GroupId) -> bool {
        !self.shared()
            || self
                .listings
                .get(self.here())
                .is_some_and(|l| l.groups.iter().any(|g| &g.id == group))
    }

    /// The machines that can work `issue`: the keeper of its work folder when it has
    /// one, else each whose file lists a checkout of every repository and a group for
    /// it, and which the issue's `machine` setting allows.
    pub fn workers(&self, issue: &Issue) -> BTreeSet<MachineId> {
        if let Some(f) = issue.folder.as_ref().and_then(|f| self.folders.get(f)) {
            return BTreeSet::from([self.keeper(f).clone()]);
        }
        let pinned = self
            .setting_text(&issue.id, Some(crate::model::Role::Author), "machine")
            .map(MachineId::new)
            .filter(|m| m.0 != LOCAL);
        self.keepers(&self.repos_of(issue))
            .into_iter()
            .filter(|m| {
                pinned
                    .as_ref()
                    .is_none_or(|p| p == m || self.minder(p) == Some(m))
            })
            .filter(|m| {
                self.listings[m]
                    .groups
                    .iter()
                    .any(|g| self.lists_for(m, &g.id, issue))
            })
            .collect()
    }

    /// Whether this machine's file lists `project`, or one of its folders or of its
    /// area's is still kept here, or no machine's file lists it.
    pub fn works_project(&self, project: &ProjectId) -> bool {
        if !self.shared() {
            return true;
        }
        let lists = |l: &crate::listing::Listing| {
            l.projects.iter().any(|p| &p.id == project) || l.areas.iter().any(|a| &a.id == project)
        };
        self.listings.get(self.here()).is_some_and(lists)
            || !self.listings.values().any(lists)
            || self
                .folders
                .values()
                .any(|f| &f.project == project && self.keeps(f))
    }

    /// Whether a live agent of `issue` runs on a machine this daemon looks after.
    pub fn runs_here(&self, issue: &IssueId) -> bool {
        self.agents.values().any(|a| {
            a.issue.as_ref() == Some(issue)
                && a.state != AgentState::Ended
                && self.reaches(&a.machine)
        })
    }

    /// Says where each issue this daemon holds is worked, when more than one machine
    /// has its repositories and the issue's home is not this one.
    pub(crate) fn homings(&self) -> Vec<Event> {
        let Some(claims) = self.claims.as_ref().filter(|_| self.shared()) else {
            return Vec::new();
        };
        let here = self.here();
        let homes = |id: &&IssueId| {
            self.issues.get(*id).is_some_and(|i| {
                i.stage != Stage::Done
                    && i.home.as_ref() != Some(here)
                    && (i.home.is_some() || self.awaits_home(i))
                    && self.workers(i).contains(here)
            })
        };
        claims
            .issues
            .iter()
            .filter(|i| claims.decides(&Stream::Issue((*i).clone())))
            .filter(homes)
            .map(|i| Event::IssueHomed {
                issue: i.clone(),
                machine: here.clone(),
            })
            .collect()
    }
}
