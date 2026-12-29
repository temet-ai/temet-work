//! The free space on the disk that holds each machine's work folders, and its two limits in
//! the machine file: below `disk_free_min` only issues with a worktree there go on, and
//! below `disk_free_stop` nothing starts there but a `low_disk` schedule.

use serde::{Deserialize, Serialize};

/// Bytes in a gigabyte, as the limits count them.
pub const GB: u64 = 1_000_000_000;

/// How old a reading may be before the Problems line says how old it is.
pub const STALE_MS: u64 = 5 * 60_000;

/// The start of the key of each machine's Problems line.
pub const KEY: &str = "disk on ";

/// What stands before the waiting issues in a machine's Problems line.
pub const WAITING: &str = "; waiting: ";

/// The gigabytes of `disk_free_stop` on a machine whose file leaves it out.
pub const FREE_STOP: u64 = 20;

/// How many waiting issues a line names before it counts the rest.
const NAMED: usize = 10;

/// The gigabytes that must stay free on a machine's disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Limits {
    /// Below it only issues with a worktree there go on (`disk_free_min`).
    pub free_min: u64,
    /// Below it nothing starts (`disk_free_stop`); never above [`Self::free_min`].
    pub free_stop: u64,
}

impl Limits {
    /// The limits of a machine, `free_stop` as [`FREE_STOP`] when it is left out.
    pub fn new(free_min: u64, free_stop: Option<u64>) -> Self {
        Self {
            free_min,
            free_stop: free_stop.unwrap_or(FREE_STOP).min(free_min),
        }
    }

    /// What `free_bytes` holds back; none at or above both limits.
    pub fn hold(&self, free_bytes: u64) -> Option<Hold> {
        let below = |gb: u64| free_bytes < gb.saturating_mul(GB);
        if below(self.free_stop) {
            Some(Hold::Everything)
        } else {
            below(self.free_min).then_some(Hold::NewWork)
        }
    }

    /// The key and the gigabytes of the limit behind `hold`: `disk_free_min` when both are
    /// the same.
    pub fn behind(&self, hold: Hold) -> (&'static str, u64) {
        if hold == Hold::Everything && self.free_stop < self.free_min {
            ("disk_free_stop", self.free_stop)
        } else {
            ("disk_free_min", self.free_min)
        }
    }
}

/// What a machine short of disk space holds back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hold {
    /// All but the work of issues with a worktree there.
    NewWork,
    /// All but a `low_disk` schedule.
    Everything,
    /// A word a newer daemon wrote.
    #[serde(other)]
    Unknown,
}

impl Hold {
    /// What still starts on the machine, in words.
    pub fn says(self) -> &'static str {
        match self {
            Self::NewWork => "only issues with a worktree there go on",
            Self::Everything => "nothing starts there but a low_disk schedule",
            Self::Unknown => "some work waits there",
        }
    }

    /// What still starts on the machine, as the value of a label.
    pub fn starts(self) -> &'static str {
        match self {
            Self::NewWork => "issues with a worktree there",
            Self::Everything => "low_disk schedules",
            Self::Unknown => "some work",
        }
    }
}

/// `issues` as the end of a line, as [`named`] gives them; empty for none.
pub fn waiting<T: std::fmt::Display>(issues: &[T]) -> String {
    if issues.is_empty() {
        return String::new();
    }
    format!("{WAITING}{}", named(issues))
}

/// The first ten of `issues` by name, and how many more there are.
pub fn named<T: std::fmt::Display>(issues: &[T]) -> String {
    let first: Vec<String> = issues.iter().take(NAMED).map(T::to_string).collect();
    let more = match issues.len().saturating_sub(NAMED) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    format!("{}{more}", first.join(", "))
}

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
