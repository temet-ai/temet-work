//! What each machine's file lists, kept as one object per machine, and the events
//! that bring the world in line with what all of them list together.

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::{FolderId, GroupId, MachineId, MilestoneId, ProjectId};
use crate::machine::Limits;
use crate::model::{
    AccountFolder, AgentSpec, Area, Folder, FolderKind, INVESTIGATE_EVERY, Role, Step,
};
use crate::settings::{FILE, Key, Scope, Value};
use crate::variants::Variant;
use crate::{Event, World};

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
    fn is(&self, f: &Folder) -> bool {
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

/// Adds to `to` each of `more` it does not hold.
fn add<T: Clone + PartialEq>(to: &mut Vec<T>, more: &[T]) {
    for item in more {
        if !to.contains(item) {
            to.push(item.clone());
        }
    }
}

/// What every file lists together, each folder with the machine whose file lists it.
struct Joined {
    list: Listing,
    keepers: Vec<MachineId>,
    /// Whether more than one machine's file is in it.
    several: bool,
}

impl Joined {
    /// `listings` as one list, the machine listed first deciding what they differ in.
    fn of(listings: &BTreeMap<MachineId, Listing>) -> Self {
        let mut order: Vec<_> = listings.iter().collect();
        order.sort_by_key(|(m, l)| (l.since_ms, *m));
        let mut all = Listing::default();
        let mut keepers = Vec::new();
        for (machine, l) in order {
            for p in &l.projects {
                if !all.projects.iter().any(|x| x.id == p.id) {
                    all.projects.push(p.clone());
                }
            }
            for f in &l.folders {
                if !all
                    .folders
                    .iter()
                    .any(|x| (&x.project, &x.machine, &x.slot) == (&f.project, &f.machine, &f.slot))
                {
                    all.folders.push(f.clone());
                    keepers.push(machine.clone());
                }
            }
            for a in &l.areas {
                match all.areas.iter_mut().find(|x| x.id == a.id) {
                    Some(x) => add(&mut x.projects, &a.projects),
                    None => all.areas.push(a.clone()),
                }
            }
            for g in &l.groups {
                match all.groups.iter_mut().find(|x| x.id == g.id) {
                    Some(x) => {
                        add(&mut x.projects, &g.projects);
                        add(&mut x.areas, &g.areas);
                        if g.milestones.is_empty() {
                            x.milestones.clear();
                        } else if !x.milestones.is_empty() {
                            add(&mut x.milestones, &g.milestones);
                        }
                    }
                    None => all.groups.push(g.clone()),
                }
            }
            for (k, v) in &l.limits {
                all.limits.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &l.accounts {
                all.accounts.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &l.variants {
                all.variants.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &l.schedules {
                all.schedules.entry(k.clone()).or_insert_with(|| v.clone());
            }
            for (k, v) in &l.settings {
                if !all.settings.iter().any(|(x, _)| x == k) {
                    all.settings.push((k.clone(), v.clone()));
                }
            }
        }
        all.settings.sort_by(|a, b| a.0.cmp(&b.0));
        Self {
            list: all,
            keepers,
            several: listings.len() > 1,
        }
    }

    /// Each folder's id in `world`: the one it has there, else `watch/1`, or
    /// `watch@quirm/1` for one its own machine's file does not list or when another
    /// machine has `watch/1`.
    fn ids(&self, world: &World) -> Vec<FolderId> {
        let mut out: Vec<FolderId> = Vec::new();
        for (f, keeper) in self.list.folders.iter().zip(&self.keepers) {
            let known = world
                .folders
                .values()
                .find(|w| f.is(w))
                .map(|w| w.id.clone());
            let id = known.unwrap_or_else(|| {
                let plain = FolderId::new(format!("{}/{}", f.project, f.slot));
                if keeper == &f.machine
                    && !world.folders.contains_key(&plain)
                    && !out.contains(&plain)
                {
                    plain
                } else {
                    FolderId::new(format!("{}@{}/{}", f.project, f.machine, f.slot))
                }
            });
            out.push(id);
        }
        out
    }

    fn slots(&self, world: &World) -> Vec<Event> {
        let mut given = self.list.limits.clone();
        for id in world.slots.keys() {
            given.entry(id.clone()).or_default();
        }
        given
            .into_iter()
            .filter(|(id, limits)| world.slots.get(id).unwrap_or(&Limits::default()) != limits)
            .map(|(machine, limits)| Event::MachineSet { machine, limits })
            .collect()
    }

    fn accounts(&self, world: &World) -> Vec<Event> {
        let gone = world
            .account_folders
            .keys()
            .filter(|name| !self.list.accounts.contains_key(*name))
            .map(|name| Event::AccountRemoved {
                account: name.clone(),
            });
        let set = self
            .list
            .accounts
            .iter()
            .filter(|(name, a)| world.account_folders.get(*name) != Some(a))
            .map(|(name, a)| Event::AccountSet {
                account: name.clone(),
                runtime: a.runtime.clone(),
                machine: a.machine.clone(),
                folder: a.folder.clone(),
            });
        gone.chain(set).collect()
    }

    fn variants(&self, world: &World) -> Vec<Event> {
        let gone = world
            .variants
            .keys()
            .filter(|id| !self.list.variants.contains_key(*id))
            .map(|id| Event::VariantRemoved { id: id.clone() });
        let set = self
            .list
            .variants
            .iter()
            .filter(|(id, v)| world.variants.get(*id) != Some(v))
            .map(|(id, v)| Event::VariantSet {
                id: id.clone(),
                variant: v.clone(),
            });
        gone.chain(set).collect()
    }

    /// What the world holds and no file lists any more.
    fn removals(&self, world: &World, ids: &BTreeSet<&FolderId>) -> Vec<Event> {
        let groups = world
            .groups
            .values()
            .filter(|g| !g.leaving && !self.list.groups.iter().any(|l| l.id == g.id))
            .map(|g| Event::GroupRemoved {
                group: g.id.clone(),
            });
        let folders = world
            .folders
            .values()
            .filter(|f| !f.leaving && !ids.contains(&f.id))
            .map(|f| Event::FolderRemoved {
                folder: f.id.clone(),
            });
        let projects = world
            .projects
            .values()
            .filter(|p| !p.leaving && !self.list.projects.iter().any(|l| l.id == p.id))
            .map(|p| Event::ProjectRemoved {
                project: p.id.clone(),
            });
        groups.chain(folders).chain(projects).collect()
    }

    fn projects(&self, world: &World) -> Vec<Event> {
        let mut out = Vec::new();
        for p in &self.list.projects {
            let tracked = self
                .list
                .areas
                .iter()
                .any(|a| !a.tracker.is_empty() && a.projects.contains(&p.id));
            let tracker = if tracked {
                String::new()
            } else {
                p.host.clone()
            };
            let same = world.projects.get(&p.id).is_some_and(|w| {
                w.listed == (tracker.clone(), p.name.clone())
                    && w.code_host == p.host
                    && w.repo == p.name
                    && !w.leaving
            });
            if !same {
                out.push(Event::ProjectAdded {
                    project: p.id.clone(),
                    tracker,
                    name: p.name.clone(),
                    code_host: Some(p.host.clone()),
                    repo: Some(p.name.clone()),
                });
            }
        }
        for a in &self.list.areas {
            if world.areas.get(&a.id) != Some(a) {
                out.push(Event::AreaDefined {
                    area: a.id.clone(),
                    name: a.name.clone(),
                    projects: a.projects.clone(),
                    tracker: a.tracker.clone(),
                    tracker_name: a.tracker_name.clone(),
                });
            }
        }
        out
    }

    fn folders(&self, world: &World, ids: &[FolderId]) -> Vec<Event> {
        let mut out = Vec::new();
        for ((f, keeper), id) in self.list.folders.iter().zip(&self.keepers).zip(ids) {
            let held = world.folders.get(id);
            let same = held.is_some_and(|w| {
                w.project == f.project
                    && w.machine == f.machine
                    && w.path == f.path
                    && w.kind == f.kind
                    && !w.leaving
            });
            if !same {
                out.push(Event::FolderAdded {
                    folder: id.clone(),
                    project: f.project.clone(),
                    machine: f.machine.clone(),
                    path: f.path.clone(),
                    kind: f.kind.clone(),
                });
            }
            if held.is_some_and(|w| w.clones) != f.clones {
                out.push(Event::FolderClones {
                    folder: id.clone(),
                    clones: f.clones,
                });
            }
            let kept = held.map_or(&f.machine, |w| world.keeper(w));
            if self.several && kept != keeper {
                out.push(Event::FolderKept {
                    folder: id.clone(),
                    keeper: keeper.clone(),
                });
            }
        }
        out
    }

    fn settings(&self, world: &World) -> Vec<Event> {
        let mut out: Vec<Event> = self
            .list
            .settings
            .iter()
            .filter(|(key, value)| {
                world
                    .settings
                    .get(key)
                    .is_none_or(|e| e.by == FILE && &e.value != value)
            })
            .map(|((scope, role, key), value)| Event::SettingSet {
                scope: scope.clone(),
                role: *role,
                key: key.clone(),
                value: value.clone(),
                by: FILE.into(),
            })
            .collect();
        let unlisted = |p: &ProjectId| {
            world.projects.contains_key(p) && !self.list.projects.iter().any(|c| &c.id == p)
        };
        for (key, entry) in &world.settings {
            let finishing = match &key.0 {
                Scope::Project(p) | Scope::Milestone { of: p, .. } => unlisted(p),
                _ => false,
            };
            if entry.by == FILE
                && !finishing
                && !self.list.settings.iter().any(|(wanted, _)| wanted == key)
            {
                out.push(Event::SettingUnset {
                    scope: key.0.clone(),
                    role: key.1,
                    key: key.2.clone(),
                    by: FILE.into(),
                });
            }
        }
        out
    }

    fn groups(&self, world: &World) -> Vec<Event> {
        let same = |g: &ListedGroup| {
            world.groups.get(&g.id).is_some_and(|w| {
                w.name == g.name
                    && w.projects == g.projects
                    && w.areas == g.areas
                    && w.milestones == g.milestones
                    && w.refining_at_once == g.refining_at_once
                    && w.queue_low == g.queue_low
                    && w.investigate_every == g.investigate_every.unwrap_or(INVESTIGATE_EVERY)
                    && w.does == g.does
                    && w.agents == g.agents
                    && !w.leaving
            })
        };
        self.list
            .groups
            .iter()
            .filter(|g| !same(g))
            .map(|g| Event::GroupCreated {
                group: g.id.clone(),
                name: g.name.clone(),
                projects: g.projects.clone(),
                areas: g.areas.clone(),
                milestones: g.milestones.clone(),
                refining_at_once: g.refining_at_once,
                model: None,
                queue_low: g.queue_low,
                investigate_every: g.investigate_every,
                does: Some(g.does.clone()),
                agents: g.agents.clone(),
            })
            .collect()
    }
}

/// The events that bring `world` in line with what `listings` list together: one for
/// each thing that is new, changed, or in no list any more, removals first. One
/// already leaving is not removed again, and one leaving that is listed again is added.
pub fn events(world: &World, listings: &BTreeMap<MachineId, Listing>) -> Vec<Event> {
    let all = Joined::of(listings);
    let ids = all.ids(world);
    let mut out = all.slots(world);
    out.extend(all.accounts(world));
    out.extend(all.variants(world));
    if all.list.schedules != world.personal_schedules {
        out.push(Event::PersonalSchedulesSet {
            definitions: all.list.schedules.clone(),
        });
    }
    out.extend(all.removals(world, &ids.iter().collect()));
    out.extend(all.projects(world));
    out.extend(all.folders(world, &ids));
    out.extend(all.settings(world));
    out.extend(all.groups(world));
    out
}

impl World {
    /// Whether the world holds `listing` as what `machine`'s file lists.
    pub fn lists_as(&self, machine: &MachineId, listing: &Listing) -> bool {
        self.listings.get(machine).is_some_and(|held| {
            let dated = Listing {
                since_ms: held.since_ms,
                ..listing.clone()
            };
            held == &dated
        })
    }

    /// The events that bring the world in line with the lists it holds; none while it
    /// holds no list.
    pub fn listing_events(&self) -> Vec<Event> {
        if self.listings.is_empty() {
            return Vec::new();
        }
        events(self, &self.listings)
    }

    /// Where this machine's file differs from one listed before it, whose value is the
    /// one in use; none when nothing differs.
    pub fn listing_problem(&self) -> Option<String> {
        let own = self.listings.get(self.here()).filter(|_| self.several())?;
        let all = Joined::of(&self.listings).list;
        let mut differs: Vec<String> = Vec::new();
        for p in &own.projects {
            if all.projects.iter().any(|x| x.id == p.id && x != p) {
                differs.push(format!("the repository of project {}", p.id));
            }
        }
        for f in &own.folders {
            if all.folders.iter().any(|x| {
                (&x.project, &x.machine, &x.slot) == (&f.project, &f.machine, &f.slot) && x != f
            }) {
                differs.push(format!(
                    "folder {} of {} on {}",
                    f.slot, f.project, f.machine
                ));
            }
        }
        for a in &own.areas {
            if all.areas.iter().any(|x| {
                x.id == a.id
                    && (&x.name, &x.tracker, &x.tracker_name)
                        != (&a.name, &a.tracker, &a.tracker_name)
            }) {
                differs.push(format!("the name or tracker of area {}", a.id));
            }
        }
        for g in &own.groups {
            let alone = |g: &ListedGroup| ListedGroup {
                projects: Vec::new(),
                areas: Vec::new(),
                milestones: Vec::new(),
                ..g.clone()
            };
            if all
                .groups
                .iter()
                .any(|x| x.id == g.id && alone(x) != alone(g))
            {
                differs.push(format!("group {}", g.id));
            }
        }
        fn values<K: Ord + std::fmt::Display, V: PartialEq>(
            what: &str,
            own: &BTreeMap<K, V>,
            all: &BTreeMap<K, V>,
        ) -> Vec<String> {
            own.iter()
                .filter(|(k, v)| all.get(k) != Some(v))
                .map(|(k, _)| format!("{what} {k}"))
                .collect()
        }
        differs.extend(values("the limits of machine", &own.limits, &all.limits));
        differs.extend(values("account", &own.accounts, &all.accounts));
        differs.extend(values("variant", &own.variants, &all.variants));
        differs.extend(values(
            "the schedules of project",
            &own.schedules,
            &all.schedules,
        ));
        for (key, value) in &own.settings {
            if !all.settings.iter().any(|(k, v)| k == key && v == value) {
                differs.push(format!("setting {} at {}", key.2, key.0));
            }
        }
        (!differs.is_empty()).then(|| {
            format!(
                "the machine file of {} differs from one listed before it, whose value is used: {}",
                self.here(),
                differs.join("; ")
            )
        })
    }
}
