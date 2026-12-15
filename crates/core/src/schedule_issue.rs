//! The issue a schedule opens: what its tracker is asked next and what each answer leads to.
//! A schedule has one issue open at a time, and a create whose answer was lost is looked for
//! before another is sent.

use crate::ids::ProjectId;
use crate::schedule::{Action, Change, Draft, ResultOfRun, Run, Template};
use crate::schedule_report::{Link, Made, Place, SKEW_MS};
use crate::schedule_run::{Execution, Phase, Window};
use crate::{Event, World};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// How long after a create was sent a tracker's list may still lack its issue.
pub const SETTLE_MS: u64 = 10 * 60_000;

/// What a schedule opened in one tracker.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Opened {
    /// The key of the last issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<String>,
    /// The create whose answer is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent: Option<Sent>,
}

/// A create that may have reached the tracker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    /// The id of the run that sent it, which its marker names.
    pub run: String,
    pub at_ms: u64,
}

/// The issue that decides whether another is opened.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Last {
    Key(String),
    /// The issue whose text has `marker` as a line, created at `since_ms` or later.
    Marked {
        marker: String,
        since_ms: u64,
    },
}

/// The next call to a run's tracker.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Find the last issue's state, then, when none is open, the changes of the window.
    Look {
        last: Option<Last>,
        changes: Option<Window>,
    },
    Create(Draft),
}

/// What a look found of the last issue.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Seen {
    Open(String),
    Closed(String),
    /// A whole list has no issue with the marker.
    Absent,
    /// There is no earlier issue.
    Nothing,
    Unknown(String),
}

/// What became of an [`Ask`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    Looked {
        last: Option<Last>,
        seen: Seen,
        changes: Result<String, String>,
    },
    Created {
        key: String,
        /// The labels and milestone the tracker did not set.
        left_out: Vec<String>,
    },
    /// Nothing was created.
    Refused(String),
    /// An issue may have been created.
    Lost(String),
}

/// The events an answer leads to, and the next call.
pub type Step = (Vec<Event>, Option<Ask>);

impl World {
    /// The tracker of `project`, as the guard against a second open issue is keyed.
    fn issue_tracker(&self, project: &ProjectId) -> Option<String> {
        let p = self.projects.get(project)?;
        (!p.tracker.is_empty()).then(|| format!("{} {}", p.tracker, p.name))
    }

    fn opened(&self, e: &Execution) -> Opened {
        let of = || {
            let tracker = self.issue_tracker(&e.window.project)?;
            let queue = self.schedule_queues.get(&e.window.project)?;
            queue.opened.get(&e.run.name)?.get(&tracker).cloned()
        };
        of().unwrap_or_default()
    }

    fn last_issue(&self, e: &Execution) -> Option<Last> {
        let Opened { last, sent } = self.opened(e);
        sent.map(|s| Last::Marked {
            marker: crate::schedule_report::made_marker(&e.window.project, &e.run.name, &s.run),
            since_ms: s.at_ms.saturating_sub(SKEW_MS),
        })
        .or(last.map(Last::Key))
    }

    /// The first unfinished run of each schedule that opens issues, on this daemon's projects.
    pub fn schedule_issues(&self) -> Vec<&Execution> {
        let mut seen = BTreeSet::new();
        self.schedule_runs
            .values()
            .filter(|e| matches!(e.run.work.action, Action::Open(_)) && e.phase != Phase::Ended)
            .filter(|e| self.decides(&e.slot.owner) && !self.held)
            .filter(|e| seen.insert((&e.window.project, &e.run.name)))
            .collect()
    }

    /// The record of a run the daemon does itself, on no machine.
    pub fn own_run(&self, p: &ProjectId, run: &Run, now: u64) -> Result<Execution, String> {
        let target = crate::schedule_run::Target {
            machine: crate::ids::MachineId::new(""),
            runner: String::new(),
            account: None,
            plugins: Vec::new(),
            session: false,
        };
        self.execution_on(p, run, target, now)
    }

    /// What to ask first for `e`, or the events that end it.
    pub fn look_for_issue(&self, e: &Execution, now: u64) -> Step {
        if !self.schedule_current(e) {
            return ended(e, ResultOfRun::Unavailable, now);
        }
        let Action::Open(template) = &e.run.work.action else {
            return Step::default();
        };
        if self.issue_tracker(&e.window.project).is_none() {
            let why = format!("{} has no tracker configured", e.window.project);
            return failed(e, why, now);
        }
        if let Err(why) = self.draft(e, template, "") {
            return failed(e, why, now);
        }
        let last = self.last_issue(e);
        let changes = template.reads_changes().then(|| e.window.clone());
        if last.is_none() && changes.is_none() {
            return self.send_issue(e, "", now);
        }
        (Vec::new(), Some(Ask::Look { last, changes }))
    }

    fn draft(&self, e: &Execution, template: &Template, changes: &str) -> Result<Draft, String> {
        let none = Default::default();
        let open = self.milestones.get(&e.window.project).unwrap_or(&none);
        template.draft(|key| e.reference(key), changes, open)
    }

    /// Reserves the create of `e`, so its answer can be lost and the issue still found.
    fn send_issue(&self, e: &Execution, changes: &str, now: u64) -> Step {
        let (Action::Open(template), Some(tracker)) =
            (&e.run.work.action, self.issue_tracker(&e.window.project))
        else {
            return Step::default();
        };
        let mut draft = match self.draft(e, template, changes) {
            Ok(draft) => draft,
            Err(why) => return failed(e, why, now),
        };
        let marker = e.marker();
        draft.body = match draft.body.trim_end() {
            "" => marker,
            body => format!("{body}\n\n{marker}"),
        };
        let mut sending = e.clone();
        sending.phase = Phase::Running;
        sending.started_ms = Some(now);
        let reserved = e.change(Change::IssueSent {
            tracker,
            sent: Sent {
                run: e.id.clone(),
                at_ms: now,
            },
        });
        (vec![reserved, sending.event()], Some(Ask::Create(draft)))
    }

    /// Takes in what became of an ask for `e`.
    pub fn issue_answered(&self, e: &Execution, answer: Answer, now: u64) -> Step {
        match answer {
            Answer::Looked {
                last,
                seen,
                changes,
            } => self.issue_seen(e, last, seen, changes, now),
            Answer::Created { key, left_out } => {
                let issue = format!("{}#{key}", e.window.project);
                let note = if left_out.is_empty() {
                    format!("opened {issue}")
                } else {
                    format!("opened {issue} without {}", left_out.join(", "))
                };
                after(
                    self.settled(e, Some(&key)),
                    self.made_issue(e, &key, note, now),
                )
            }
            Answer::Refused(why) => after(self.settled(e, None), failed(e, why, now)),
            Answer::Lost(why) => failed(
                e,
                format!("the tracker's answer was lost, so the next run looks first: {why}"),
                now,
            ),
        }
    }

    /// The end of a run that opened the issue `key`.
    fn made_issue(&self, e: &Execution, key: &str, note: String, now: u64) -> Step {
        let project = &e.window.project;
        let mut e = e.clone();
        e.note = Some(note);
        e.made = self.schedule_source(project, false).map(|source| {
            let place = Place {
                source,
                key: key.to_owned(),
            };
            let links = vec![Link { place, url: None }];
            self.linked(
                project,
                Made {
                    links,
                    missed: Vec::new(),
                },
            )
        });
        ended(&e, ResultOfRun::Passed, now)
    }

    /// The create of `e` is known to have made the issue `key`, or none.
    fn settled(&self, e: &Execution, key: Option<&String>) -> Vec<Event> {
        let trackers = self
            .schedule_queues
            .get(&e.window.project)
            .and_then(|q| q.opened.get(&e.run.name));
        trackers
            .into_iter()
            .flatten()
            .filter(|(_, o)| o.sent.as_ref().is_some_and(|s| s.run == e.id))
            .map(|(tracker, _)| settles(e, tracker, &e.id, key.cloned()))
            .collect()
    }

    fn issue_seen(
        &self,
        e: &Execution,
        last: Option<Last>,
        seen: Seen,
        changes: Result<String, String>,
        now: u64,
    ) -> Step {
        if last != self.last_issue(e) {
            return Step::default();
        }
        let Some(tracker) = self.issue_tracker(&e.window.project) else {
            return Step::default();
        };
        let sent = self.opened(e).sent;
        let mine = sent.as_ref().is_some_and(|s| s.run == e.id);
        let settle = |key: Option<String>| {
            sent.iter()
                .map(|s| settles(e, &tracker, &s.run, key.clone()))
                .collect::<Vec<_>>()
        };
        let found = match seen {
            Seen::Unknown(why) => {
                return failed(e, format!("the last issue cannot be checked: {why}"), now);
            }
            Seen::Open(key) | Seen::Closed(key) if mine => {
                let note = format!("opened {}#{key}", e.window.project);
                let passed = self.made_issue(e, &key, note, now);
                return after(settle(Some(key)), passed);
            }
            Seen::Open(key) => {
                let project = &e.window.project;
                let why = format!("{project}#{key}, the last issue it opened, is still open");
                let result = ResultOfRun::Skipped(why.into());
                return after(settle(Some(key)), ended(e, result, now));
            }
            Seen::Absent if sent.as_ref().is_some_and(|s| now < s.at_ms + SETTLE_MS) => {
                let why = "a create sent less than ten minutes ago has no known answer";
                return failed(e, why.into(), now);
            }
            Seen::Absent => settle(None),
            Seen::Closed(key) => settle(Some(key)),
            Seen::Nothing => Vec::new(),
        };
        if !self.schedule_current(e) {
            return after(found, ended(e, ResultOfRun::Unavailable, now));
        }
        if self.held {
            return (found, None);
        }
        after(
            found,
            match changes {
                Ok(changes) => self.send_issue(e, &changes, now),
                Err(why) => failed(e, format!("the changes cannot be read: {why}"), now),
            },
        )
    }
}

fn settles(e: &Execution, tracker: &str, run: &str, key: Option<String>) -> Event {
    e.change(Change::IssueSettled {
        tracker: tracker.to_owned(),
        run: run.to_owned(),
        key,
    })
}

fn after(mut events: Vec<Event>, (more, ask): Step) -> Step {
    events.extend(more);
    (events, ask)
}

fn failed(e: &Execution, why: String, now: u64) -> Step {
    ended(e, ResultOfRun::Failed(why.into()), now)
}

fn ended(e: &Execution, result: ResultOfRun, now: u64) -> Step {
    let mut e = e.clone();
    e.cleaned = true;
    (e.finish(result, now), None)
}
