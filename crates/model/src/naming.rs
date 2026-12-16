//! The name of the machine older objects call `local`: what a world holds on
//! `local` becomes the named machine's, as an event applies and at each load.

use std::collections::BTreeMap;

use crate::ids::MachineId;
use crate::model::{Account, Agent, Issue};
use crate::world::LOCAL;

/// `local` and the name it is given.
pub struct Naming<'a>(pub &'a MachineId);

impl Naming<'_> {
    pub fn id(&self, machine: &mut MachineId) {
        if machine.0 == LOCAL {
            machine.clone_from(self.0);
        }
    }

    pub fn account(&self, account: &mut Account) {
        self.id(&mut account.machine);
    }

    pub fn keys<K: Ord + Clone, V>(&self, map: &mut BTreeMap<K, V>, name: impl Fn(&Self, &mut K)) {
        let renamed: Vec<(K, K)> = map
            .keys()
            .filter_map(|k| {
                let mut to = k.clone();
                name(self, &mut to);
                (&to != k).then(|| (k.clone(), to))
            })
            .collect();
        for (from, to) in renamed {
            if let Some(v) = map.remove(&from) {
                map.entry(to).or_insert(v);
            }
        }
    }

    pub fn agent(&self, agent: &mut Agent) {
        self.id(&mut agent.machine);
    }

    pub fn issue(&self, issue: &mut Issue) {
        issue.tidy.name_local(self);
    }
}

impl crate::schedule_run::Target {
    pub fn name_local(&mut self, n: &Naming<'_>) {
        n.id(&mut self.machine);
        if let Some(a) = &mut self.account {
            n.account(a);
        }
    }
}
