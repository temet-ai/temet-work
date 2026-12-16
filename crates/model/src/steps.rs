//! An issue's steps, each one run of a stage, numbered by the daemon that decides for the issue
//! ([`World::decides`]). A start is refused while a step of that stage, seat and kind is open
//! under a lease, or within a minute of its last start unless a person asked to run it again.

use crate::ids::IssueId;
use std::collections::{BTreeMap, BTreeSet};

/// A step by its issue and number.
pub type Key = (IssueId, u32);

/// The lease of each open step on an issue this daemon decides for, by step and
/// by when it passes. Renewals change it in memory only, so a step's record keeps
/// the lease of its start or its last change.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leases<K = Key> {
    until: BTreeMap<K, u64>,
    due: BTreeSet<(u64, K)>,
}

impl<K> Default for Leases<K> {
    fn default() -> Self {
        Self {
            until: BTreeMap::new(),
            due: BTreeSet::new(),
        }
    }
}

impl<K: Ord + Clone> Leases<K> {
    /// The lease of `key`, if it has one.
    pub fn of(&self, key: &K) -> Option<u64> {
        self.until.get(key).copied()
    }

    /// Moves the lease of `key` on to `until`, or keeps it when it runs
    /// later already.
    pub fn raise(&mut self, key: &K, until: u64) {
        let at = self.of(key).map_or(until, |kept| kept.max(until));
        self.set(key, at);
    }

    /// Sets the lease of `key` to `until`, earlier or later than it was.
    pub fn set(&mut self, key: &K, until: u64) {
        self.remove(key);
        self.until.insert(key.clone(), until);
        self.due.insert((until, key.clone()));
    }

    pub fn remove(&mut self, key: &K) {
        if let Some(at) = self.until.remove(key) {
            self.due.remove(&(at, key.clone()));
        }
    }

    /// The keys whose lease passed by `now_ms`, first passed first.
    pub fn passed(&self, now_ms: u64) -> impl Iterator<Item = &K> {
        self.due
            .iter()
            .take_while(move |(at, _)| *at <= now_ms)
            .map(|(_, k)| k)
    }

    /// When the next lease after `now_ms` passes.
    pub fn next_after(&self, now_ms: u64) -> Option<u64> {
        self.due.iter().map(|(at, _)| *at).find(|at| *at > now_ms)
    }

    /// Keeps only the leases of the keys `keep` is true for.
    pub fn retain(&mut self, keep: impl Fn(&K) -> bool) {
        let gone: Vec<K> = self.until.keys().filter(|k| !keep(k)).cloned().collect();
        for k in &gone {
            self.remove(k);
        }
    }
}
