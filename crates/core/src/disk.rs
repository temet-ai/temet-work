//! The free space on the disk that holds each machine's work folders, and the
//! limit a person sets for it (`disk_free_min` in the machine file). Below its
//! limit a machine starts no new agent; the agents running there go on.
//!
//! Neither the limits nor the readings are built from events. The daemon puts
//! the limits in the world from the machine file ([`crate::Host::set_disk_limits`]),
//! and the part that runs programs on machines reads the free space and gives
//! it to the host after each batch ([`crate::Part::disk_free`]). So what the
//! loop holds on them is only the effects that would start something: which
//! issue is taken or placed, and in which folder, depends on the events alone,
//! and a replay builds the same state.

use std::collections::{BTreeMap, BTreeSet};

use crate::effect::Effect;
use crate::ids::MachineId;
use crate::model::{DiskReading, Role};
use crate::world::{LOCAL, World};

/// Bytes in a gigabyte, as `disk_free_min` counts them.
pub const GB: u64 = 1_000_000_000;

/// How old a reading may be before the Problems line says how old it is.
pub const STALE_MS: u64 = 5 * 60_000;

/// The start of the key of each machine's Problems line.
const KEY: &str = "disk on ";

/// Whether `key` is a machine's disk line in Problems, so the host can drop
/// the old ones before it puts in the current ones.
pub fn of_disk(key: &str) -> bool {
    key.starts_with(KEY)
}

/// `bytes` as gigabytes, to one decimal place: `12.3 GB`.
pub fn gigabytes(bytes: u64) -> String {
    let tenths = bytes / (GB / 10);
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

impl World {
    /// The machines whose disk is read: this one always, and each machine with
    /// a work folder the configuration still lists, in id order.
    pub fn disk_machines(&self) -> Vec<MachineId> {
        let mut machines: BTreeSet<MachineId> = self
            .folders
            .values()
            .filter(|f| !f.leaving)
            .map(|f| f.machine.clone())
            .collect();
        machines.insert(MachineId::new(LOCAL));
        machines.into_iter().collect()
    }

    /// The paths on `machine` whose disks are read: each work folder there the
    /// configuration still lists, then the daemon's worktrees and readers'
    /// folders, which have the same paths on every machine. Each once, in that
    /// order.
    pub fn disk_paths(&self, machine: &MachineId) -> Vec<String> {
        let mut paths: Vec<String> = Vec::new();
        let folders = self
            .folders
            .values()
            .filter(|f| !f.leaving && &f.machine == machine)
            .map(|f| f.path.clone());
        let daemon = [&self.worktrees, &self.readers]
            .into_iter()
            .flatten()
            .map(|p| p.to_string_lossy().into_owned());
        for path in folders.chain(daemon) {
            if !path.is_empty() && !paths.contains(&path) {
                paths.push(path);
            }
        }
        paths
    }

    /// The free bytes and the limit in gigabytes of `machine`, when it has a
    /// limit and its latest reading is below it. A machine with no limit, or
    /// not read yet, is never short.
    pub fn disk_short(&self, machine: &MachineId) -> Option<(u64, u64)> {
        let limit = *self.disk_limits.get(machine)?;
        let reading = self.disk_free.get(machine)?;
        (reading.free_bytes < limit.saturating_mul(GB)).then_some((reading.free_bytes, limit))
    }

    /// The machine `effect` would start something on: an agent, or the
    /// preparation of a work folder, which writes there. A review round starts a
    /// reviewer only when none runs on the issue; with one running it is told,
    /// and starts nothing. `None` for an effect that starts nothing.
    pub fn start_machine(&self, effect: &Effect) -> Option<MachineId> {
        let folder_machine = |f| self.folders.get(f).map(|f| f.machine.clone());
        match effect {
            Effect::StartAgent {
                role,
                issue,
                folder,
                ..
            } => match folder {
                Some(f) => folder_machine(f),
                None if *role == Role::Author => Some(MachineId::new(LOCAL)),
                None => Some(self.reader_place(self.issues.get(issue)?, *role).0),
            },
            Effect::StartReview { issue, .. } if self.running(issue, Role::Reviewer).is_none() => {
                Some(self.reader_place(self.issues.get(issue)?, Role::Reviewer).0)
            }
            Effect::Prepare { folder, .. } => folder_machine(folder),
            Effect::RunBugTest { issue, .. } => {
                folder_machine(self.issues.get(issue)?.folder.as_ref()?)
            }
            Effect::Investigate { group } => {
                Some(self.investigator_place(self.groups.get(group)?).0)
            }
            _ => None,
        }
    }

    /// Whether `effect` would start something on a machine whose disk is below
    /// its limit ([`World::disk_short`]). The loop drops it, and
    /// [`World::missing`] asks again after each batch, so it starts once the
    /// machine has room again.
    pub(crate) fn waits_for_disk(&self, effect: &Effect) -> bool {
        self.start_machine(effect)
            .is_some_and(|m| self.disk_short(&m).is_some())
    }

    /// A Problems line for each machine below its limit, by its key
    /// (`disk on MACHINE`): its free space, its limit and that no new agent
    /// starts there, with how old the reading is once it is older than
    /// [`STALE_MS`] at `now_ms`.
    pub fn disk_problems(&self, now_ms: u64) -> BTreeMap<String, String> {
        self.disk_machines()
            .into_iter()
            .filter_map(|m| {
                let (free, limit) = self.disk_short(&m)?;
                let age = self
                    .disk_free
                    .get(&m)
                    .map_or(0, |r| now_ms.saturating_sub(r.read_ms));
                let old = if age > STALE_MS {
                    format!(", read {} minutes ago", age / 60_000)
                } else {
                    String::new()
                };
                Some((
                    format!("{KEY}{m}"),
                    format!(
                        "{} free on the disk of its work folders, below its disk_free_min of \
                         {limit} GB; no new agent starts there{old}",
                        gigabytes(free)
                    ),
                ))
            })
            .collect()
    }

    /// What `temet-work status` says of `machine`'s disk: its free space or
    /// that it is not read yet, then its limit or that it has none, and that no
    /// agent starts there while it is below the limit.
    pub fn disk_line(&self, machine: &MachineId) -> String {
        let free = self.disk_free.get(machine).map_or_else(
            || "not read yet".to_string(),
            |r: &DiskReading| format!("{} free", gigabytes(r.free_bytes)),
        );
        let limit = self
            .disk_limits
            .get(machine)
            .map_or_else(|| "no limit".to_string(), |gb| format!("limit {gb} GB"));
        let held = if self.disk_short(machine).is_some() {
            "; no agent starts there"
        } else {
            ""
        };
        format!("{free}, {limit}{held}")
    }
}
