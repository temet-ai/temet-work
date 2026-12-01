//! A code host's channel: where its service hears, without asking, that a
//! repository's pull requests or their CI changed, such as the repository's
//! webhook deliveries. A delivery only says which pull requests to read: the
//! read asks the code host as always, so nothing a delivery carries reaches
//! the loop.
//!
//! The part follows a repository's channel when its project's
//! `webhook_channel` setting names one. While the channel is connected, a pull
//! request in review is read when a delivery names it or the whole repository,
//! and once after each connect, and not on its `ci_every` timer; while it is
//! not, the timer runs as it does without a channel. After a delivery says
//! the branch they merge into moved, each one is read at once and again
//! `ci_every` later, when the code host has worked out whether it conflicts.
//! While an issue merges, the main pipeline after each merge is read again
//! when a delivery says the default branch or its CI changed, and not on the
//! timer while it runs.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, PoisonError};

pub use temet_work_core::work::Wake;

/// What a channel holds for one repository, as [`Channel::take`] gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// Whether the channel is connected now.
    pub connected: bool,
    /// How many times it has connected since the repository was followed. A
    /// rise means deliveries may have been missed while it was down, so its pull
    /// requests in review are read once.
    pub connects: u64,
    /// The pull requests, by number, that a delivery since the last take says
    /// changed: the pull request itself, a review, or its CI.
    pub pulls: BTreeSet<String>,
    /// Whether a delivery since the last take may concern any of the
    /// repository's pull requests, such as a push to a branch or CI that names
    /// none, so each one in review is read.
    pub every_pull: bool,
    /// Whether a delivery since the last take says the branch pull requests
    /// merge into moved, as a push to the default branch does. The code host
    /// may not have worked out yet whether each one now conflicts, and it sends
    /// nothing once it has, so each one in review is read again `ci_every`
    /// later.
    pub base_moved: bool,
    /// Whether a delivery since the last take says the default branch moved
    /// or its CI changed, so a main pipeline read after a merge is read again.
    pub main_ci: bool,
    /// Why the last delivery for the repository was refused, such as a
    /// signature that does not match its secret; none once one is taken in.
    pub refused: Option<String>,
}

/// A code host service's channel. It is called on the daemon's loop, while a
/// call may hold the code host, so it answers from what it holds and does no
/// I/O of its own on the caller's thread.
pub trait Channel: Send + Sync {
    /// Follows the channel at `url` for `repo`, the code host's name for it.
    /// The same address again changes nothing; another starts over; an empty
    /// one stops following.
    fn follow(&self, repo: &str, url: &str);

    /// What came in for `repo` since the last take, and its state now. A
    /// repository not followed is not connected.
    fn take(&self, repo: &str) -> Heard;

    /// Takes the wake its own thread calls after each delivery it keeps and
    /// after each connect or drop, so the part takes them in at once.
    fn wake_with(&self, wake: Wake);

    /// Whether this part reports `repo`'s channel state to the loop
    /// ([`temet_work_core::Event::ChannelChanged`]). A channel another part
    /// follows too, as GitHub's tracker does a repository's, has one of them
    /// report it, so each change is logged once.
    fn reports(&self, repo: &str) -> bool {
        let _ = repo;
        true
    }
}

/// A channel in memory, for tests: a test connects, drops and delivers.
#[derive(Default)]
pub struct FakeChannel {
    state: Mutex<FakeState>,
}

#[derive(Default)]
struct FakeState {
    /// The address followed, by repository.
    followed: BTreeMap<String, String>,
    heard: BTreeMap<String, Heard>,
    wake: Wake,
}

impl FakeChannel {
    fn with(&self, f: impl FnOnce(&mut FakeState)) {
        let wake = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            f(&mut state);
            state.wake.clone()
        };
        wake.wake();
    }

    /// Connects `repo`'s channel.
    pub fn connect(&self, repo: &str) {
        self.with(|s| {
            let h = s.heard.entry(repo.to_string()).or_default();
            h.connected = true;
            h.connects += 1;
        });
    }

    /// Drops `repo`'s channel.
    pub fn drop_connection(&self, repo: &str) {
        self.with(|s| s.heard.entry(repo.to_string()).or_default().connected = false);
    }

    /// A delivery that names pull request `number` of `repo`, or every one
    /// when there is no number.
    pub fn changed(&self, repo: &str, number: Option<&str>) {
        self.with(|s| {
            let h = s.heard.entry(repo.to_string()).or_default();
            match number {
                Some(n) => {
                    h.pulls.insert(n.to_string());
                }
                None => h.every_pull = true,
            }
            h.refused = None;
        });
    }

    /// A delivery that says the branch `repo`'s pull requests merge into moved.
    pub fn base_moved(&self, repo: &str) {
        self.with(|s| {
            let h = s.heard.entry(repo.to_string()).or_default();
            h.every_pull = true;
            h.base_moved = true;
            h.main_ci = true;
            h.refused = None;
        });
    }

    /// A delivery that says CI on `repo`'s default branch changed.
    pub fn main_ci(&self, repo: &str) {
        self.with(|s| {
            let h = s.heard.entry(repo.to_string()).or_default();
            h.main_ci = true;
            h.refused = None;
        });
    }

    /// A delivery for `repo` refused, for `why`.
    pub fn refuse(&self, repo: &str, why: &str) {
        self.with(|s| s.heard.entry(repo.to_string()).or_default().refused = Some(why.into()));
    }

    /// The address `repo` is followed at, if it is.
    pub fn followed(&self, repo: &str) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.followed.get(repo).cloned()
    }
}

impl Channel for FakeChannel {
    fn follow(&self, repo: &str, url: &str) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if url.is_empty() {
            state.followed.remove(repo);
            state.heard.remove(repo);
        } else if state.followed.get(repo).map(String::as_str) != Some(url) {
            state.followed.insert(repo.into(), url.into());
        }
    }

    fn take(&self, repo: &str) -> Heard {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.followed.contains_key(repo) {
            return Heard::default();
        }
        let h = state.heard.entry(repo.to_string()).or_default();
        let taken = h.clone();
        h.pulls.clear();
        h.every_pull = false;
        h.base_moved = false;
        h.main_ci = false;
        taken
    }

    fn wake_with(&self, wake: Wake) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .wake = wake;
    }
}
