//! What this daemon may write and decide when several daemons share one
//! store: each writes the rows of the streams it holds, and starts agents,
//! merges and investigations only under its own claims.

use crate::ids::{IssueId, ProjectId};
use crate::stream::Stream;
use std::collections::{BTreeMap, BTreeSet};

/// The claims this daemon holds, as its store last granted or renewed them, and what pauses its
/// work. It is not built from events and not stored. A world without it is a lone daemon's,
/// which writes and decides everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Claims {
    /// The name this daemon goes by in the store, which the ids of the agents
    /// it starts carry, so two daemons never give out the same one.
    pub daemon: String,
    /// Whether it holds its own origin stream: the problems only it observes.
    pub origin: bool,
    /// Whether it holds the global stream: settings, groups, rules, folders,
    /// investigations and outside clients' writes.
    pub global: bool,
    /// The projects it holds: their own events, and the issues of theirs that
    /// no other daemon holds.
    pub projects: BTreeSet<ProjectId>,
    /// The issues it holds, which it alone works.
    pub issues: BTreeSet<IssueId>,
    /// The streams other daemons hold, with each one's name.
    pub others: BTreeMap<Stream, String>,
    /// Why it decides nothing now, when it does not: its claims went
    /// unrenewed too long, so another daemon may be taking them over.
    pub paused: Option<String>,
    /// The projects whose work it has paused, each with why: an event its
    /// build cannot read, until it is upgraded.
    pub paused_projects: BTreeMap<ProjectId, String>,
}

impl Claims {
    /// Whether this daemon writes the events and rows of `stream`: it holds
    /// it, or no other daemon does and it holds what covers it.
    pub fn writes(&self, stream: &Stream) -> bool {
        let free = |s: &Stream| !self.others.contains_key(s);
        let project = |p: &ProjectId| {
            self.projects.contains(p) || (self.global && free(&Stream::Project(p.clone())))
        };
        match stream {
            Stream::Global => self.global,
            Stream::Project(p) => project(p),
            Stream::Issue(i) => self.issues.contains(i) || (free(stream) && project(&i.project)),
            Stream::Origin(daemon) => self.origin && *daemon == self.daemon,
        }
    }

    /// The daemon that holds a project, and why its work is paused when this one does.
    pub fn project_holder(&self, project: &ProjectId) -> (Option<&str>, Option<&str>) {
        if !self.projects.contains(project) {
            let other = self.others.get(&Stream::Project(project.clone()));
            return (other.map(String::as_str), None);
        }
        let paused = self
            .paused
            .as_ref()
            .or_else(|| self.paused_projects.get(project));
        (Some(&self.daemon), paused.map(String::as_str))
    }

    /// Whether this daemon decides for `stream` now: it holds it, and neither
    /// it nor the stream's project is paused. An issue is decided only under
    /// its own claim, never under its project's alone.
    pub fn decides(&self, stream: &Stream) -> bool {
        if self.paused.is_some() {
            return false;
        }
        match stream {
            Stream::Global => self.global,
            Stream::Project(p) => {
                self.projects.contains(p) && !self.paused_projects.contains_key(p)
            }
            Stream::Issue(i) => {
                self.issues.contains(i) && !self.paused_projects.contains_key(&i.project)
            }
            Stream::Origin(_) => self.writes(stream),
        }
    }

    /// Which of 16 slots the decisions this daemon numbers fall in, from its
    /// name, so two daemons deciding at once never take the same number.
    pub fn slot(&self) -> u64 {
        self.daemon
            .bytes()
            .fold(0u64, |h, b| h.wrapping_mul(31).wrapping_add(u64::from(b)))
            % DECISION_SLOTS
    }
}

/// How many daemons' decisions interleave in the numbers.
pub const DECISION_SLOTS: u64 = 16;
