//! Agents whose turn ended on a usage limit. The daemon keeps no limit of its
//! own: it sends such an agent `continue` after a wait that grows with each turn
//! in a row that ends on a limit ([`wait_ms`]).

/// One minute, in milliseconds.
const MINUTE_MS: u64 = 60_000;

/// How long after a turn ends on a usage limit the daemon sends `continue`, by
/// how many turns in a row have: 15, 30 and 60 minutes, then every 2 hours.
pub fn wait_ms(in_row: u32) -> u64 {
    match in_row {
        0 | 1 => 15 * MINUTE_MS,
        2 => 30 * MINUTE_MS,
        3 => 60 * MINUTE_MS,
        _ => 120 * MINUTE_MS,
    }
}
