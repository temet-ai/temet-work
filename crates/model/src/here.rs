//! This daemon's own machine among the machines of the world: its name, the
//! machines it looks after, and which machine works an issue when several
//! machines' files list its project ([`crate::listing`]).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use crate::ids::MachineId;
use crate::world::LOCAL;

pub static UNNAMED: LazyLock<MachineId> = LazyLock::new(|| MachineId::new(LOCAL));

/// How a daemon runs a program on each machine, taken from its world.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    pub here: MachineId,
    /// Whether `local` is this daemon's machine too.
    pub local: bool,
    /// The machines it looks after besides its own; none when it looks after all.
    pub others: Option<BTreeSet<MachineId>>,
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
