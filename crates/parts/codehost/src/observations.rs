//! Ordering of overlapping pull reads and deliveries within this daemon.

use crate::{Pull, PullState};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use temet_work_world::unheld::{Observation, PullId};

#[derive(Default)]
struct Entry {
    started: u64,
    accepted: u64,
    pending: Option<Observation>,
}

type Entries = BTreeMap<PullId, Arc<Mutex<Entry>>>;

#[derive(Clone, Default)]
pub(super) struct Pulls(Arc<Mutex<Entries>>);

pub(super) struct Reading {
    id: PullId,
    entry: Arc<Mutex<Entry>>,
    started: u64,
}

impl Pulls {
    pub fn start(&self, host: &str, repo: &str, number: &str) -> Reading {
        let id = PullId {
            host: host.into(),
            repo: repo.into(),
            number: number.into(),
        };
        let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let entry = entries.entry(id.clone()).or_default().clone();
        let started = {
            let mut e = entry.lock().unwrap_or_else(PoisonError::into_inner);
            e.started += 1;
            e.started
        };
        Reading { id, entry, started }
    }

    pub fn take(&self) -> Vec<Observation> {
        let mut seen = Vec::new();
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|_, entry| {
                let mut e = entry.lock().unwrap_or_else(PoisonError::into_inner);
                seen.extend(e.pending.take());
                Arc::strong_count(entry) > 1
            });
        seen
    }
}

impl Reading {
    pub fn read(&self, p: &Pull) {
        if p.number == self.id.number && !p.from_fork {
            self.accept(p.state, &p.branch);
        }
    }

    pub fn accept(&self, state: PullState, branch: &str) {
        if state == PullState::Open && (branch.is_empty() || branch.chars().any(char::is_control)) {
            return;
        }
        let mut entry = self.entry.lock().unwrap_or_else(PoisonError::into_inner);
        if self.started >= entry.accepted {
            entry.accepted = self.started;
            entry.pending = Some(Observation::Pull {
                id: self.id.clone(),
                branch: (state == PullState::Open).then(|| branch.into()),
            });
        }
    }
}
