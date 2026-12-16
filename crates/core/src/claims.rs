//! What this daemon may write and decide when several daemons share one
//! store: each writes the rows of the streams it holds, and starts agents,
//! merges and investigations only under its own claims.

use crate::world::World;
pub use temet_work_model::claims::Claims;
use temet_work_model::claims::DECISION_SLOTS;

/// `n`, or for a daemon that shares its store the first number from `n`
/// in its own slot ([`Claims::slot`]).
pub(crate) fn decision_number(world: &World, n: u64) -> u64 {
    match &world.claims {
        Some(c) => {
            let slot = c.slot();
            n + (slot + DECISION_SLOTS - n % DECISION_SLOTS) % DECISION_SLOTS
        }
        None => n,
    }
}
