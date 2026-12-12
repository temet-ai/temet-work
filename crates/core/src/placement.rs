//! Where an agent runs: an author's work folders on its machine, the issues
//! waiting for one, a reader's folder and the checkout it shares, and why a ready
//! issue does not start (`docs/settings.md`, `docs/configuration.md`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;

use crate::ids::{AgentId, FolderId, GroupId, IssueId, MachineId, MilestoneId, ProjectId};
use crate::launch::Launch;
use crate::model::{Agent, AgentState, FolderKind, Group, Issue, Role, Stage};
use crate::world::{LOCAL, World};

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
enum Step<'a> {
    /// It is done and holds nothing.
    Done,
    /// It holds the issue, and the walk goes no further.
    Holds(Hold),
    /// It is open and in scope, and the walk follows its own dependencies.
    Open(&'a Issue),
}

impl World {
    /// The machine `issue`'s agents of `role` must run on, when a level sets
    /// `machine`. When none does, an author takes a folder on any machine and
    /// any other agent runs on this one, in its readers' folder.
    pub fn machine_for(&self, issue: &IssueId, role: Role) -> Option<MachineId> {
        self.setting_text(issue, Some(role), "machine")
            .map(MachineId::new)
    }

    /// The id of the repository `issue` is worked in.
    pub(crate) fn folders_of(&self, issue: &Issue) -> ProjectId {
        self.repo_of(issue)
            .map_or_else(|| issue.id.project.clone(), |p| p.id.clone())
    }

    /// The folder the readers of `project` on `machine` share: [`World::readers_folder_in`]
    /// the machine's checkout, else the project's empty folder in [`World::readers`].
    /// None when the world has no readers' folder.
    pub fn readers_folder(&self, project: &ProjectId, machine: &MachineId) -> Option<PathBuf> {
        let readers = self.readers.as_ref()?;
        Some(match self.checkout_on(project, machine) {
            Some(c) => self.readers_folder_in(project, &c.path),
            None => readers.join(&project.0),
        })
    }

    /// The readers' worktree of the checkout at `checkout`: `readers` in the
    /// worktrees folder the project's stage file sets ([`World::worktrees_root`]).
    pub fn readers_folder_in(&self, project: &ProjectId, checkout: &str) -> PathBuf {
        std::path::Path::new(&self.worktrees_root(project, checkout)).join("readers")
    }

    /// The checkout of `project` on `machine` that a listed worktree folder is
    /// made from, or a main folder is; a folder leaving or being removed, and a
    /// clone listed by path, give none.
    pub fn checkout_on(&self, project: &ProjectId, machine: &MachineId) -> Option<Checkout> {
        self.folders
            .values()
            .filter(|f| {
                f.project == *project && f.machine == *machine && !f.leaving && f.removing.is_none()
            })
            .find_map(|f| match &f.kind {
                FolderKind::Worktree { checkout } => Some(Checkout {
                    path: checkout.clone(),
                    clones: f.clones,
                }),
                FolderKind::Main => Some(Checkout {
                    path: f.path.clone(),
                    clones: f.clones,
                }),
                FolderKind::Clone => None,
            })
    }

    /// Whether a folder that is not leaving or being removed still has the
    /// checkout at `path` of `project` on `machine`.
    pub(crate) fn checkout_path_listed(
        &self,
        project: &ProjectId,
        machine: &MachineId,
        path: &str,
    ) -> bool {
        self.folders.values().any(|f| {
            f.project == *project
                && f.machine == *machine
                && !f.leaving
                && f.removing.is_none()
                && match &f.kind {
                    FolderKind::Worktree { checkout } => checkout == path,
                    FolderKind::Main => f.path == path,
                    FolderKind::Clone => false,
                }
        })
    }

    /// Whether the checkout the leaving folder `f` is of, or is, is still held
    /// by another folder; a clone listed by path has none, and any checkout of
    /// the project on its machine counts.
    pub(crate) fn checkout_listed(&self, f: &crate::model::Folder) -> bool {
        match &f.kind {
            FolderKind::Worktree { checkout } => {
                self.checkout_path_listed(&f.project, &f.machine, checkout)
            }
            FolderKind::Main => self.checkout_path_listed(&f.project, &f.machine, &f.path),
            FolderKind::Clone => self.checkout_on(&f.project, &f.machine).is_some(),
        }
    }

    /// What the readers' folder of `project` on `machine` is: a checkout
    /// shared by the project's readers there, or an empty folder.
    pub fn readers_folder_on(&self, project: &ProjectId, machine: &MachineId) -> ReadersFolder {
        if self.readers.is_some() && self.checkout_on(project, machine).is_some() {
            ReadersFolder::Checkout(project.clone())
        } else {
            ReadersFolder::Empty
        }
    }

    /// What the readers' folder a reader of `role` on `issue` runs in is
    /// ([`World::reader_place`]).
    pub fn reader_reads(&self, issue: &Issue, role: Role) -> ReadersFolder {
        let (machine, _) = self.reader_place(issue, role);
        self.readers_folder_on(&self.folders_of(issue), &machine)
    }

    /// What the readers' folder a running reader runs in is, on the machine it
    /// runs on; empty for an author.
    pub fn reads_of(&self, agent: &Agent) -> ReadersFolder {
        match self.readers_project(agent.role, agent.issue.as_ref(), &agent.group) {
            Some(project) => self.readers_folder_on(&project, &agent.machine),
            None => ReadersFolder::Empty,
        }
    }

    /// The project whose readers' folder a reader of `role` on `issue`, or an
    /// investigator of `group`, runs in; none for an author or an analyst.
    fn readers_project(
        &self,
        role: Role,
        issue: Option<&IssueId>,
        group: &GroupId,
    ) -> Option<ProjectId> {
        match (role, issue) {
            (Role::Author | Role::Analyst, _) => None,
            (_, Some(id)) => Some(self.folders_of(self.issues.get(id)?)),
            (_, None) => self.group_repos(self.groups.get(group)?).into_iter().next(),
        }
    }

    /// Whether an agent other than `except` runs in `project`'s readers'
    /// folder on `machine`.
    pub fn readers_folder_in_use(
        &self,
        project: &ProjectId,
        machine: &MachineId,
        except: Option<&AgentId>,
    ) -> bool {
        self.agents.values().any(|a| {
            Some(&a.id) != except
                && a.state != AgentState::Ended
                && a.folder.is_none()
                && a.machine == *machine
                && self
                    .readers_project(a.role, a.issue.as_ref(), &a.group)
                    .as_ref()
                    == Some(project)
        })
    }

    /// The project and checkout a reader's launch makes its readers' folder a
    /// worktree of before it starts, and whether another reader is in it now;
    /// none for an author, an agent in no folder, or no checkout there.
    pub fn readers_checkout(&self, launch: &Launch) -> Option<ReadersCheckout> {
        if launch.folder.is_some() {
            return None;
        }
        let folder = launch.brief.folder.as_ref()?;
        let project = self.readers_project(
            launch.brief.role,
            launch.brief.issue.as_ref(),
            &launch.group,
        )?;
        if self.readers_folder(&project, &launch.machine).as_ref() != Some(folder) {
            return None;
        }
        let checkout = self.checkout_on(&project, &launch.machine)?;
        let in_use = self.readers_folder_in_use(&project, &launch.machine, Some(&launch.agent));
        Some(ReadersCheckout {
            project,
            checkout,
            in_use,
        })
    }

    /// The machine and folder a reader of `role` on `issue` runs in: the
    /// readers' folder of the repository the issue is worked in, on the machine
    /// its `machine` setting names, else this one.
    pub(crate) fn reader_place(&self, issue: &Issue, role: Role) -> (MachineId, Option<PathBuf>) {
        let machine = self
            .machine_for(&issue.id, role)
            .unwrap_or_else(|| MachineId::new(LOCAL));
        let folder = self.readers_folder(&self.folders_of(issue), &machine);
        (machine, folder)
    }

    /// The free work folders the author of `issue` is given, one in each
    /// repository it changes, on its `machine` when one is set. The first one
    /// must be on a machine with a free build slot ([`World::slot_free`]).
    pub(crate) fn author_folders(&self, issue: &Issue) -> Option<Vec<FolderId>> {
        let repos = self.repos_of(issue);
        let first = repos.first()?.clone();
        let room = |f: &crate::model::Folder| f.project != first || self.slot_free(&f.machine);
        if let Some(machine) = self.machine_for(&issue.id, Role::Author) {
            if !self.slot_free(&machine) {
                return None;
            }
            return self.free_folders(&repos, |f| f.machine == machine);
        }
        let any = self.free_folders(&repos, room)?;
        let wanted = self.pinned_wants();
        let spare = self.free_folders(&repos, |f| {
            room(f) && !wanted.contains(&(f.project.clone(), f.machine.clone()))
        });
        Some(spare.unwrap_or(any))
    }

    /// The machine `issue` wants a build slot on: its first folder's while its author
    /// works or fixes, its reviewer's while in review. None at other stages, once
    /// approved, and while a person has stopped one of its agents.
    pub fn slot_wanted(&self, issue: &Issue) -> Option<MachineId> {
        if self.stopped_issues.contains_key(&issue.id) {
            return None;
        }
        if let Some(job) = issue.preparing() {
            return self
                .stage_folder(issue, &job.repo)
                .map(|f| f.machine.clone());
        }
        if self.bug_test_due(issue).is_some() {
            return issue
                .folder
                .as_ref()
                .and_then(|f| self.folders.get(f))
                .map(|f| f.machine.clone());
        }
        if issue.in_pre_worktree_review() {
            return None;
        }
        match issue.stage {
            Stage::Working | Stage::Fixing { .. } => issue
                .folder
                .as_ref()
                .and_then(|f| self.folders.get(f))
                .map(|f| f.machine.clone()),
            Stage::InReview { .. } | Stage::Arbitration { .. }
                if !issue.review_ok
                    && (matches!(issue.stage, Stage::InReview { .. })
                        || issue.active_reviews().any(|r| !r.arbitrating)) =>
            {
                Some(self.reader_place(issue, Role::Reviewer).0)
            }
            _ => None,
        }
    }

    /// How many issues and eval cases hold a build slot on `machine`.
    pub fn slots_in_use(&self, machine: &MachineId) -> usize {
        self.issue_slots(machine) + self.case_slots(machine)
    }

    /// How many issues hold a build slot on `machine`.
    fn issue_slots(&self, machine: &MachineId) -> usize {
        self.slot_holders.values().filter(|m| *m == machine).count()
    }

    /// Whether `machine` has a build slot free for an issue: always, when it has no
    /// limit. Slots that eval cases hold do not count against an issue.
    pub fn slot_free(&self, machine: &MachineId) -> bool {
        self.slots
            .get(machine)
            .is_none_or(|n| self.issue_slots(machine) < *n)
    }

    /// Whether `machine` has a build slot that neither an issue nor an eval case holds.
    pub fn slot_spare(&self, machine: &MachineId) -> bool {
        self.slots
            .get(machine)
            .is_none_or(|n| self.slots_in_use(machine) < *n)
    }

    /// The machine `issue` waits for a build slot on: it wants one on a
    /// machine with a limit, and holds none there.
    pub fn slot_short(&self, issue: &Issue) -> Option<MachineId> {
        let machine = self.slot_wanted(issue)?;
        (self.slots.contains_key(&machine) && self.slot_holders.get(&issue.id) != Some(&machine))
            .then_some(machine)
    }

    /// The machine a ready issue's author waits for a build slot on, when a
    /// folder it could be given is free and only the slots keep it from
    /// starting.
    pub fn author_slot_wait(&self, issue: &Issue) -> Option<MachineId> {
        if self.paused(issue)
            || self.stopped_issues.contains_key(&issue.id)
            || !self.waits_for_author(issue)
            || self.author_folders(issue).is_some()
        {
            return None;
        }
        let repos = self.repos_of(issue);
        let free = match self.machine_for(&issue.id, Role::Author) {
            Some(machine) => self.free_folders(&repos, |f| f.machine == machine)?,
            None => self.free_folders(&repos, |_| true)?,
        };
        self.folders.get(free.first()?).map(|f| f.machine.clone())
    }

    /// Gives up and gives out build slots: an issue whose slot is not on the
    /// machine it wants one on now gives it up, and the issues that want one get
    /// one while their machine has one free, in the order their group takes them.
    pub(crate) fn settle_slots(&mut self) {
        let given_up: Vec<IssueId> = self
            .slot_holders
            .iter()
            .filter(|(id, m)| {
                self.issues
                    .get(*id)
                    .and_then(|i| self.slot_wanted(i))
                    .as_ref()
                    != Some(*m)
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in given_up {
            self.slot_holders.remove(&id);
        }
        let mut waiting: Vec<(&Issue, MachineId)> = self
            .issues
            .values()
            .filter(|i| !self.slot_holders.contains_key(&i.id) && !self.paused(i))
            .filter_map(|i| Some((i, self.slot_wanted(i)?)))
            .collect();
        let orders: BTreeMap<&GroupId, BTreeMap<IssueId, usize>> = waiting
            .iter()
            .filter_map(|(i, _)| i.group.as_ref())
            .filter_map(|g| Some((g, self.order(self.groups.get(g)?))))
            .collect();
        waiting.sort_by_key(|(i, _)| {
            let place = i
                .group
                .as_ref()
                .and_then(|g| orders.get(g))
                .and_then(|o| o.get(&i.id).copied())
                .unwrap_or(usize::MAX);
            (place, i.order, i.id.key.clone())
        });
        let waiting: Vec<(IssueId, MachineId)> = waiting
            .into_iter()
            .map(|(i, m)| (i.id.clone(), m))
            .collect();
        for (id, machine) in waiting {
            if self.slot_free(&machine) {
                self.slot_holders.insert(id, machine);
            }
        }
    }

    /// Whether `effect` would start or tell an author or a reviewer on an issue
    /// that waits for a build slot ([`World::slot_short`]). The loop drops it,
    /// and [`World::missing`] asks again once the issue holds a slot.
    pub(crate) fn waits_for_slot(&self, effect: &crate::effect::Effect) -> bool {
        use crate::effect::Effect;
        let issue = match effect {
            Effect::StartReview { issue, .. }
            | Effect::RequestFix { issue, .. }
            | Effect::StartAgent {
                issue,
                role: Role::Author | Role::Reviewer,
                ..
            } => issue,
            Effect::RunStage { issue, .. }
            | Effect::PrepareReview { issue, .. }
            | Effect::RunBugTest { issue, .. } => issue,
            _ => return false,
        };
        self.issues
            .get(issue)
            .is_some_and(|i| self.slot_short(i).is_some())
    }

    /// The repository and machine of every folder a ready issue pinned to a
    /// machine could use, in any group: one whose author waits for a folder and
    /// for nothing else.
    fn pinned_wants(&self) -> BTreeSet<(ProjectId, MachineId)> {
        self.issues
            .values()
            .filter(|i| self.waits_for_author(i))
            .filter_map(|i| Some((i, self.machine_for(&i.id, Role::Author)?)))
            .flat_map(|(i, machine)| {
                self.repos_of(i)
                    .into_iter()
                    .map(move |repo| (repo, machine.clone()))
            })
            .collect()
    }

    /// Whether `issue` is ready for an author and waits for a work folder alone:
    /// refined, and nothing in [`World::start_waits`] holds it.
    fn waits_for_author(&self, issue: &Issue) -> bool {
        issue.stage == Stage::Ready
            && issue
                .group
                .as_ref()
                .and_then(|g| self.groups.get(g))
                .is_some_and(|g| self.start_waits(g, issue).is_empty())
    }

    /// Why `issue`, ready and taken by `group`, would not start once a work
    /// folder is free; nothing when it would. It waits when its group no longer
    /// covers it, and on each dependency that is not done, followed nearest first.
    pub fn start_waits(&self, group: &Group, issue: &Issue) -> Vec<StartWait> {
        let wait = |why| StartWait {
            issue: issue.id.clone(),
            group: group.id.clone(),
            why,
        };
        let not_done = |on: &Issue, through: Vec<IssueId>| Why::On {
            on: on.id.clone(),
            through,
            hold: Hold::NotDone(on.stage),
        };
        let mut out: Vec<StartWait> = self
            .unlisted(group, issue)
            .map(|u| wait(Why::OutOfScope(u)))
            .into_iter()
            .collect();
        if issue.depends_on.contains(&issue.id) {
            out.push(wait(not_done(issue, Vec::new())));
        }
        let mut met: Vec<Result<StartWait, (&Issue, Vec<IssueId>)>> = Vec::new();
        let mut seen = BTreeSet::from([&issue.id]);
        let mut next = VecDeque::from([(issue, Vec::new())]);
        while let Some((from, through)) = next.pop_front() {
            for id in from.depends_on.iter().chain(&from.pieces) {
                if !seen.insert(id) {
                    continue;
                }
                match self.step(group, id) {
                    Step::Done => {}
                    Step::Holds(hold) => met.push(Ok(wait(Why::On {
                        on: id.clone(),
                        through: through.clone(),
                        hold,
                    }))),
                    Step::Open(on) => {
                        met.push(Err((on, through.clone())));
                        let mut path = through.clone();
                        path.push(id.clone());
                        next.push_back((on, path));
                    }
                }
            }
        }
        let reach: BTreeMap<&IssueId, Option<BTreeSet<&IssueId>>> = met
            .iter()
            .filter_map(|m| m.as_ref().err().map(|(on, _)| *on))
            .chain([issue])
            .map(|i| (&i.id, self.reach(group, i)))
            .collect();
        let far_end = |id: &IssueId| {
            reach.get(id).and_then(Option::as_ref).is_some_and(|ahead| {
                ahead.iter().all(|a| {
                    reach
                        .get(a)
                        .and_then(Option::as_ref)
                        .is_some_and(|back| back.contains(id))
                })
            })
        };
        let mut ends: Vec<&IssueId> = Vec::new();
        for m in met {
            match m {
                Ok(w) => out.push(w),
                Err((on, through)) if far_end(&on.id) => {
                    let named = ends.iter().any(|e| {
                        reach
                            .get(e)
                            .and_then(Option::as_ref)
                            .is_some_and(|r| r.contains(&on.id))
                    });
                    if !named {
                        ends.push(&on.id);
                        out.push(wait(not_done(on, through)));
                    }
                }
                Err(_) => {}
            }
        }
        out
    }

    /// What dependency `id` of a ready issue in `group` is to the walk. One the
    /// world never synced holds it, unless the name is one nothing matches, which
    /// no group can cover.
    fn step(&self, group: &Group, id: &IssueId) -> Step<'_> {
        let Some(on) = self.issues.get(id) else {
            return Step::Holds(if id.unmatched().is_some() {
                Hold::OutOfScope(None)
            } else {
                Hold::NeverSynced
            });
        };
        if on.stage == Stage::Done {
            return Step::Done;
        }
        let left_out = on
            .milestone
            .as_ref()
            .filter(|m| !group.milestones.is_empty() && !group.milestones.contains(m));
        let needed = self
            .groups
            .values()
            .any(|g| !g.leaving && self.needed_by(g, on));
        if self.takes(group, on)
            || needed
            || (left_out.is_none() && self.groups.values().any(|g| self.takes(g, on)))
        {
            Step::Open(on)
        } else {
            Step::Holds(Hold::OutOfScope(left_out.cloned()))
        }
    }

    /// The open issues in scope that `issue` leads to through its dependencies,
    /// itself among them; `None` when one of them, or `issue`, depends on an
    /// issue that holds for another reason.
    fn reach<'a>(&'a self, group: &Group, issue: &'a Issue) -> Option<BTreeSet<&'a IssueId>> {
        let mut seen = BTreeSet::from([&issue.id]);
        let mut todo = vec![issue];
        while let Some(from) = todo.pop() {
            for id in from.depends_on.iter().chain(&from.pieces) {
                match self.step(group, id) {
                    Step::Done => {}
                    Step::Holds(_) => return None,
                    Step::Open(on) => {
                        if seen.insert(&on.id) {
                            todo.push(on);
                        }
                    }
                }
            }
        }
        Some(seen)
    }

    /// Every ready issue whose author waits for a work folder on a set machine,
    /// and for nothing else, such as an issue it depends on or its group's scope.
    /// Only authors wait for a folder: a reader runs in its readers' folder.
    pub fn machine_waits(&self) -> Vec<Waiting> {
        self.issues
            .values()
            .filter_map(|i| self.machine_wait(i))
            .collect()
    }

    fn machine_wait(&self, i: &Issue) -> Option<Waiting> {
        if self.paused(i) || !self.waits_for_author(i) {
            return None;
        }
        let machine = self.machine_for(&i.id, Role::Author)?;
        let repos = self.repos_of(i);
        if self
            .free_folders(&repos, |f| f.machine == machine)
            .is_some()
        {
            return None;
        }
        let none_in = repos.into_iter().find(|repo| {
            !self
                .folders
                .values()
                .any(|f| &f.project == repo && f.machine == machine)
        });
        Some(Waiting {
            issue: i.id.clone(),
            machine,
            none_in,
        })
    }
}

/// Local paths are compared lexically, without requiring the machine to be online.
fn absolute(path: &str) -> Option<PathBuf> {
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

fn unique(projects: BTreeSet<ProjectId>) -> Result<Option<ProjectId>, String> {
    if projects.len() > 1 {
        let ids = projects.into_iter().map(|p| p.0).collect::<Vec<_>>();
        return Err(format!(
            "more than one project matches this folder: {}",
            ids.join(", ")
        ));
    }
    Ok(projects.into_iter().next())
}

impl World {
    /// The deepest configured checkout or work folder containing this path.
    pub fn project_at(&self, machine: &MachineId, path: &str) -> Result<Option<ProjectId>, String> {
        let path = absolute(path).ok_or("project-of needs an absolute path")?;
        let mut depth = 0;
        let mut found = BTreeSet::new();
        for f in self.folders.values().filter(|f| {
            &f.machine == machine
                && !f.leaving
                && f.removing.is_none()
                && self.projects.get(&f.project).is_none_or(|p| !p.leaving)
        }) {
            let checkout = match &f.kind {
                FolderKind::Worktree { checkout } => Some(checkout.as_str()),
                FolderKind::Main => Some(f.path.as_str()),
                FolderKind::Clone => None,
            };
            for root in checkout
                .into_iter()
                .chain(std::iter::once(f.work_path()))
                .filter_map(absolute)
            {
                if path.starts_with(&root) {
                    let n = root.components().count();
                    if n > depth {
                        found.clear();
                        depth = n;
                    }
                    if n == depth {
                        found.insert(f.project.clone());
                    }
                }
            }
        }
        unique(found)
    }
}

#[test]
fn project_of_matches_configured_paths_on_one_machine() {
    use crate::Event;
    let mut w = World::default();
    let on = MachineId::new("pseudopolis");
    let watch = ProjectId::new("watch");
    let guild = ProjectId::new("guild");
    for (k, id, path, kind) in [
        (
            "f1",
            watch.clone(),
            "/srv/slots/watch",
            FolderKind::Worktree {
                checkout: "/srv/ankh-morpork/watch".into(),
            },
        ),
        (
            "f2",
            guild.clone(),
            "/srv/ankh-morpork/watch/guild",
            FolderKind::Main,
        ),
        ("f3", watch.clone(), "/srv/shared", FolderKind::Clone),
    ] {
        w.apply(&Event::FolderAdded {
            folder: FolderId::new(k),
            project: id,
            machine: on.clone(),
            path: path.into(),
            kind,
        });
    }
    let slot = FolderId::new("f1");
    w.folders.get_mut(&slot).expect("slot").work = Some("/srv/slots/issue-12".into());
    for (path, project) in [
        ("/srv/ankh-morpork/watch", Some(&watch)),
        (
            "/srv/ankh-morpork/watch/.work/worktrees/issue-12",
            Some(&watch),
        ),
        ("/srv//ankh-morpork/watch/./guild/records", Some(&guild)),
        ("/srv/ankh-morpork/watch/guild/../clocks", Some(&watch)),
        ("/srv/ankh-morpork/watchmakers", None),
        ("/srv/slots/issue-12/src", Some(&watch)),
        ("/srv/shared", Some(&watch)),
    ] {
        assert_eq!(
            w.project_at(&on, path).expect("path").as_ref(),
            project,
            "{path}"
        );
        assert_eq!(w.project_at(&MachineId::new("ankh"), path), Ok(None));
    }
    w.folders.get_mut(&slot).expect("slot").leaving = true;
    assert_eq!(w.project_at(&on, "/srv/ankh-morpork/watch"), Ok(None));
    assert!(w.project_at(&on, "watch").is_err());
}
