//! Admission of sessions and project commands on a machine.

use crate::Stream;
use crate::ids::MachineId;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Slot {
    pub owner: Stream,
    pub machine: MachineId,
    pub command: bool,
    pub job: String,
}
