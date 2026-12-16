//! A project's client leases: a lock an outside client takes on a project under
//! a `kind` and `key` of its own, so that one process at a time does what the
//! lease is for. Each new holder gets the next epoch and names it to renew.

pub use temet_work_model::leases::{LeaseKey, Terms, Took};

use crate::event::Event;
use crate::ids::ProjectId;
use crate::model::{ClientLease, LEASE_MOST_MS};
use crate::stream::Stream;
use crate::world::World;
use std::collections::BTreeSet;

impl World {
    /// Whether this daemon keeps `project`'s leases: it writes the project's
    /// stream, and its work there is not paused.
    pub fn keeps_leases(&self, project: &ProjectId) -> bool {
        self.writes(&Stream::Project(project.clone())) && self.works_on(project)
    }
}

impl World {
    /// Moves the term of `lease`, which its holder took again or renewed, to
    /// its `until_ms`, in memory only.
    pub fn set_lease_term(&mut self, lease: &ClientLease) {
        let key = (lease.project.clone(), lease.kind.clone(), lease.key.clone());
        self.lease_terms.set(&key, lease.until_ms);
    }

    /// A [`Event::LeaseLapsed`] for each held lease whose term passed at
    /// `now_ms`, on a project this daemon keeps the leases of.
    pub fn lapsed_leases(&self, now_ms: u64) -> Vec<Event> {
        self.lease_terms
            .passed(now_ms)
            .filter_map(|k| self.client_leases.get(k).map(|l| (k, l)))
            .filter(|(_, l)| l.holder.is_some() && self.keeps_leases(&l.project))
            .map(|(k, l)| Event::LeaseLapsed {
                lease: ClientLease {
                    holder: None,
                    until_ms: self.lease_terms.of(k).unwrap_or(l.until_ms),
                    ..l.clone()
                },
            })
            .collect()
    }

    /// When the next lease term after `now_ms` passes, so the daemon is called
    /// then; `None` when no lease is held.
    pub fn lease_due_ms(&self, now_ms: u64) -> Option<u64> {
        self.lease_terms.next_after(now_ms)
    }

    /// Gives each held lease on `projects` (every project when none) that this
    /// daemon keeps a term of at least [`LEASE_MOST_MS`] from `now_ms`.
    pub fn raise_client_leases(&mut self, now_ms: u64, projects: Option<&BTreeSet<ProjectId>>) {
        let keys: Vec<LeaseKey> = self
            .client_leases
            .iter()
            .filter(|(_, l)| l.holder.is_some())
            .filter(|(_, l)| projects.is_none_or(|p| p.contains(&l.project)))
            .filter(|(_, l)| self.keeps_leases(&l.project))
            .map(|(k, _)| k.clone())
            .collect();
        for k in &keys {
            self.lease_terms.raise(k, now_ms + LEASE_MOST_MS);
        }
    }

    /// Drops the term of each lease on a project this daemon no longer keeps
    /// the leases of: their keeper holds them.
    pub fn drop_unkept_lease_terms(&mut self) {
        let kept: BTreeSet<ProjectId> = self
            .client_leases
            .keys()
            .map(|(p, _, _)| p)
            .filter(|p| self.keeps_leases(p))
            .cloned()
            .collect();
        self.lease_terms.retain(|(p, _, _)| kept.contains(p));
    }

    /// The terms the leases' records give, for a world loaded from them.
    pub(crate) fn index_client_leases(&mut self) {
        self.lease_terms = Terms::default();
        let held: Vec<(LeaseKey, u64)> = self
            .client_leases
            .iter()
            .filter(|(_, l)| l.holder.is_some() && self.keeps_leases(&l.project))
            .map(|(k, l)| (k.clone(), l.until_ms))
            .collect();
        for (k, u) in &held {
            self.lease_terms.set(k, *u);
        }
    }

    /// Keeps `lease` as an event brings it, with its term when it is held
    /// on a project this daemon keeps the leases of.
    pub(crate) fn keep_lease(&mut self, lease: &ClientLease) {
        let key = (lease.project.clone(), lease.kind.clone(), lease.key.clone());
        if lease.holder.is_some() && self.keeps_leases(&lease.project) {
            self.lease_terms.set(&key, lease.until_ms);
        } else {
            self.lease_terms.remove(&key);
        }
        self.client_leases.insert(key, lease.clone());
    }
}
