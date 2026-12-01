//! A tracker's channel: where its service hears, without asking, that a
//! project's issues or milestones changed, such as a repository's webhook
//! deliveries. A delivery only says to sync: the sync reads the tracker as
//! always, so nothing a delivery carries reaches the loop.
//!
//! The part follows a project's channel when its `webhook_channel` setting
//! names one. While the channel is connected, the project is synced when a
//! delivery says something changed and once after each connect, and not on
//! its `sync_every` timer; while it is not, the timer runs as it does without
//! a channel.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

pub use temet_work_core::work::Wake;

/// What a channel holds for one project, as [`Channel::take`] gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Heard {
    /// Whether the channel is connected now.
    pub connected: bool,
    /// How many times it has connected since the project was followed. A rise
    /// means deliveries may have been missed while it was down, so the project
    /// is synced once.
    pub connects: u64,
    /// Whether a delivery since the last take says the project's issues or
    /// milestones changed.
    pub changed: bool,
    /// Why the last delivery for the project was refused, such as a signature
    /// that does not match its secret; none once one is taken in.
    pub refused: Option<String>,
}

/// A tracker service's channel. It is called on the daemon's loop, while a
/// call may hold the tracker, so it answers from what it holds and does no
/// I/O of its own on the caller's thread.
pub trait Channel: Send + Sync {
    /// Follows the channel at `url` for `project`, the tracker's name for it.
    /// The same address again changes nothing; another starts over; an empty
    /// one stops following.
    fn follow(&self, project: &str, url: &str);

    /// What came in for `project` since the last take, and its state now. A
    /// project not followed is not connected.
    fn take(&self, project: &str) -> Heard;

    /// Takes the wake its own thread calls after each delivery it keeps and
    /// after each connect or drop, so the part takes them in at once.
    fn wake_with(&self, wake: Wake);

    /// Whether this part reports `project`'s channel state to the loop
    /// ([`temet_work_core::Event::ChannelChanged`]). A channel another part
    /// follows too, as GitHub's code host does a repository's, has one of them
    /// report it, so each change is logged once.
    fn reports(&self, project: &str) -> bool {
        let _ = project;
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
    /// The address followed, by project.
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

    /// Connects `project`'s channel.
    pub fn connect(&self, project: &str) {
        self.with(|s| {
            let h = s.heard.entry(project.to_string()).or_default();
            h.connected = true;
            h.connects += 1;
        });
    }

    /// Drops `project`'s channel.
    pub fn drop_connection(&self, project: &str) {
        self.with(|s| s.heard.entry(project.to_string()).or_default().connected = false);
    }

    /// A delivery that says `project` changed.
    pub fn changed(&self, project: &str) {
        self.with(|s| {
            let h = s.heard.entry(project.to_string()).or_default();
            h.changed = true;
            h.refused = None;
        });
    }

    /// A delivery for `project` refused, for `why`.
    pub fn refuse(&self, project: &str, why: &str) {
        self.with(|s| s.heard.entry(project.to_string()).or_default().refused = Some(why.into()));
    }

    /// The address `project` is followed at, if it is.
    pub fn followed(&self, project: &str) -> Option<String> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state.followed.get(project).cloned()
    }
}

impl Channel for FakeChannel {
    fn follow(&self, project: &str, url: &str) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if url.is_empty() {
            state.followed.remove(project);
            state.heard.remove(project);
        } else if state.followed.get(project).map(String::as_str) != Some(url) {
            state.followed.insert(project.into(), url.into());
        }
    }

    fn take(&self, project: &str) -> Heard {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if !state.followed.contains_key(project) {
            return Heard::default();
        }
        let h = state.heard.entry(project.to_string()).or_default();
        let taken = h.clone();
        h.changed = false;
        taken
    }

    fn wake_with(&self, wake: Wake) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .wake = wake;
    }
}
