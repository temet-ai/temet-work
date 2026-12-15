//! The name of the machine older objects call `local`: what a world holds on
//! `local` becomes the named machine's, as an event applies and at each load.

use std::collections::{BTreeMap, BTreeSet};

use crate::ids::MachineId;
use crate::model::{Account, Agent, Issue};
use crate::world::{LOCAL, World};

/// `local` and the name it is given.
pub(crate) struct Naming<'a>(pub &'a MachineId);

impl Naming<'_> {
    pub(crate) fn id(&self, machine: &mut MachineId) {
        if machine.0 == LOCAL {
            machine.clone_from(self.0);
        }
    }

    fn account(&self, account: &mut Account) {
        self.id(&mut account.machine);
    }

    fn keys<K: Ord + Clone, V>(&self, map: &mut BTreeMap<K, V>, name: impl Fn(&Self, &mut K)) {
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

    pub(crate) fn agent(&self, agent: &mut Agent) {
        self.id(&mut agent.machine);
    }

    pub(crate) fn issue(&self, issue: &mut Issue) {
        issue.tidy.name_local(self);
    }
}

impl World {
    /// Gives every object on `local` the machine's name, and every later load the same.
    /// A `machine` setting and a stage file's `on` keep the word, which each daemon
    /// reads as its own machine ([`World::on`]).
    pub(crate) fn name_local(&mut self, machine: &MachineId) {
        if machine.0 == LOCAL {
            return;
        }
        let n = Naming(machine);
        for f in self.folders.values_mut() {
            n.id(&mut f.machine);
            if let Some(r) = &mut f.removing {
                n.id(&mut r.machine);
            }
            if let Some(k) = &mut f.keeper {
                n.id(k);
            }
        }
        self.agents.values_mut().for_each(|a| n.agent(a));
        self.issues.values_mut().for_each(|i| n.issue(i));
        for ledger in self.tidy.values_mut() {
            ledger.name_local(&n);
        }
        for step in self.steps.values_mut() {
            n.id(&mut step.machine);
            if let Some(was) = &mut step.was {
                n.id(&mut was.machine);
            }
        }
        for lease in self.client_leases.values_mut() {
            if let Some(h) = &mut lease.holder {
                n.id(&mut h.machine);
            }
        }
        for feed in self.repository_feeds.values_mut() {
            n.keys(&mut feed.disk, |n, k| n.id(k));
        }
        for attempts in self.launches.values_mut() {
            attempts.iter_mut().for_each(|a| n.id(&mut a.machine));
        }
        for a in self.account_folders.values_mut() {
            n.id(&mut a.machine);
        }
        for m in self.legacy_slot_holders.values_mut() {
            n.id(m);
        }
        for case in self.cases.values_mut() {
            if let Some(m) = &mut case.slot {
                n.id(m);
            }
        }
        for e in self.schedule_runs.values_mut() {
            n.id(&mut e.slot.machine);
            e.target.name_local(&n);
        }
        for q in self.schedule_queues.values_mut() {
            for e in q.entries.values_mut() {
                if let Some(t) = &mut e.target {
                    t.name_local(&n);
                }
            }
        }
        n.keys(&mut self.slots, |n, k| n.id(k));
        n.keys(&mut self.disk_limits, |n, k| n.id(k));
        n.keys(&mut self.requests, |n, k| n.id(&mut k.machine));
        n.keys(&mut self.grants, |n, k| n.id(&mut k.machine));
        n.keys(&mut self.health, Naming::account);
        self.active_slots = std::mem::take(&mut self.active_slots)
            .into_iter()
            .map(|mut s| {
                n.id(&mut s.machine);
                s
            })
            .collect::<BTreeSet<_>>();
    }
}

impl crate::schedule_run::Target {
    fn name_local(&mut self, n: &Naming<'_>) {
        n.id(&mut self.machine);
        if let Some(a) = &mut self.account {
            n.account(a);
        }
    }
}
