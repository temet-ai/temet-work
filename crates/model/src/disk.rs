//! The free space on the disk that holds each machine's work folders, and the
//! limit a person sets for it (`disk_free_min` in the machine file). Below its
//! limit a machine starts no new agent; the agents running there go on.

/// Bytes in a gigabyte, as `disk_free_min` counts them.
pub const GB: u64 = 1_000_000_000;

/// How old a reading may be before the Problems line says how old it is.
pub const STALE_MS: u64 = 5 * 60_000;

/// The start of the key of each machine's Problems line.
pub const KEY: &str = "disk on ";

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
