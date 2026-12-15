use super::{Overlap, Payload, Schedule, Tick, Timing, Work};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    pub serial: u64,
    pub entries: BTreeMap<String, Entry>,
    /// The runs that ended in the last day, whose issues and pull requests are still looked for.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub recent: BTreeMap<u64, crate::schedule_report::Past>,
    /// What a person set with `schedule on` and `schedule off`, by schedule name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub switches: BTreeMap<String, Switch>,
    /// What each schedule opened in each tracker. It outlives the schedule's entry and its runs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub opened: BTreeMap<String, BTreeMap<String, crate::schedule_issue::Opened>>,
}

/// How far the newest run no longer kept had read.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reached {
    pub run: u64,
    pub through: Option<String>,
    pub commit: Option<String>,
}

/// A person's setting of one schedule and how often it was set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switch {
    pub off: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub tick: Tick,
    pub wake_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missed {
    pub first_ms: u64,
    pub last_ms: u64,
    pub count: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    Time(u64),
    Signal(String),
    Retry(u64),
    After {
        name: String,
        run: u64,
        passed: bool,
    },
    Person,
}

/// The most passed times a waiting run keeps among its causes, the newest ones.
const TIMES: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub due_ms: u64,
    pub arrival: u64,
    pub attempt: u8,
    pub causes: Vec<Cause>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Box<Payload>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub name: String,
    pub id: u64,
    pub input: Waiting,
    pub work: Work,
}

impl Run {
    pub fn lookup(&self, key: &str) -> Option<String> {
        self.input.payload.as_ref()?.lookup(key)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Activation {
    pub at_ms: u64,
    pub position: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(default)]
    pub activated_after: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<crate::schedule_run::Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reached: Option<Reached>,
    /// The newest run that passed.
    #[serde(default)]
    pub passed: u64,
    /// The runs that failed or were missed since, each told by a notice.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub went_wrong: BTreeSet<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<Activation>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    retry_inputs: BTreeMap<u64, Waiting>,
    pub key: String,
    /// Whether it takes no arrival until it is activated again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dormant: bool,
    pub next: Option<Alarm>,
    pub waiting: Option<Waiting>,
    pub active: BTreeMap<u64, u8>,
    pub starts: VecDeque<Start>,
    pub missed: Option<Missed>,
    pub problem: Option<Problem>,
    /// What the waiting run waits for, when that is more than its time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waits: Option<Diagnostic>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    pub id: u64,
    pub at_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String")]
pub struct Diagnostic(String);

impl From<String> for Diagnostic {
    fn from(reason: String) -> Self {
        let line = reason.lines().next().unwrap_or_default().trim();
        Self(
            crate::redact::text(line)
                .chars()
                .filter(|c| !c.is_control())
                .take(300)
                .collect(),
        )
    }
}

impl Diagnostic {
    pub fn text(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Problem {
    Unavailable,
    Refused(Diagnostic),
    Exhausted(Diagnostic),
}

impl Problem {
    pub(super) fn description(&self) -> String {
        match self {
            Self::Unavailable => "No part could start the schedule.".into(),
            Self::Refused(why) => format!("Schedule dispatch refused. {}", why.0),
            Self::Exhausted(why) => format!("Schedule failed with no retries left. {}", why.0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResultOfRun {
    Passed,
    /// It had nothing to do, for the reason it gives.
    Skipped(Diagnostic),
    Failed(Diagnostic),
    Refused(Diagnostic),
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
    Placed {
        target: Box<crate::schedule_run::Target>,
    },
    Execution(Box<crate::schedule_run::Execution>),
    Enabled {
        key: String,
        next: Option<Alarm>,
    },
    Removed,
    Elapsed {
        previous: Alarm,
        next: Option<Alarm>,
        missed: Option<Missed>,
        ready: Option<u64>,
    },
    Triggered {
        cause: Cause,
    },
    /// A person asked for a run now.
    Asked,
    /// A person turned the schedule on or off.
    Switched {
        off: bool,
    },
    Matched {
        payload: Box<Payload>,
    },
    Requested {
        id: u64,
    },
    Finished {
        id: u64,
        result: ResultOfRun,
    },
    /// What an ended run made, as its sources list it.
    Made {
        id: u64,
        made: crate::schedule_report::Made,
    },
    /// A report is about to be put in its comment.
    Sending {
        to: String,
        sent: crate::schedule_report::Sent,
    },
    Sent {
        to: String,
        sent: crate::schedule_report::Sent,
        outcome: crate::schedule_report::Delivered,
    },
    /// Ended runs no longer kept, with their texts.
    Pruned {
        runs: Vec<u64>,
    },
    /// What the waiting run waits for.
    Waits {
        why: Diagnostic,
    },
    /// A run is about to create an issue in a tracker.
    IssueSent {
        tracker: String,
        sent: crate::schedule_issue::Sent,
    },
    /// The create a run sent made the issue `key`, or none.
    IssueSettled {
        tracker: String,
        run: String,
        key: Option<String>,
    },
    /// A run of these milestones, or a pause of them, in one step.
    Milestones {
        action: crate::milestone_run::Action,
        until: Option<crate::view::StageWord>,
        until_stage: Option<String>,
        milestones: Vec<crate::ids::MilestoneId>,
    },
}

impl Missed {
    /// What was missed, in words.
    pub(crate) fn words(&self) -> String {
        let at = |ms: u64| {
            i64::try_from(ms)
                .ok()
                .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
                .map_or_else(String::new, |t| {
                    t.strftime("%Y-%m-%d %H:%M UTC").to_string()
                })
        };
        if self.count == 1 {
            return format!("its run at {}", at(self.first_ms));
        }
        format!(
            "{} runs from {} to {}",
            self.count,
            at(self.first_ms),
            at(self.last_ms)
        )
    }
}

impl Entry {
    /// Records that the run `id` passed, which sets the older ones right.
    fn went_right(&mut self, id: u64) {
        self.passed = self.passed.max(id);
        let newest = self.passed;
        self.went_wrong.retain(|run| *run > newest);
    }

    /// Records that the run `id` failed or was missed, and keeps the newest `keep` of those.
    fn went_bad(&mut self, id: u64, keep: usize) {
        if id > self.passed {
            self.went_wrong.insert(id);
        }
        while self.went_wrong.len() > keep {
            self.went_wrong.pop_first();
        }
    }

    /// Keeps how far a run had read once its row goes.
    pub(crate) fn keep_place(&mut self, e: &crate::schedule_run::Execution) {
        if e.definition == self.key
            && e.run.id > self.activated_after
            && e.read_on()
            && self.reached.as_ref().is_none_or(|r| r.run < e.run.id)
        {
            self.reached = Some(Reached {
                run: e.run.id,
                through: e.window.through.clone(),
                commit: e.commit.clone(),
            });
        }
    }

    /// An entry that starts counting after `serial`, with the admitted runs and recent
    /// starts of the dormant entry of the same definition it replaces.
    pub(super) fn activated(key: &str, serial: u64, old: Option<Self>) -> Self {
        let (active, starts) = old
            .filter(|e| e.dormant && e.key == key)
            .map(|e| (e.active, e.starts))
            .unwrap_or_default();
        Self {
            activated_after: serial,
            key: key.to_owned(),
            active,
            starts,
            ..Self::default()
        }
    }

    fn sleep(&mut self) {
        self.dormant = true;
        self.next = None;
        self.waiting = None;
        self.waits = None;
        self.retry_inputs.clear();
        self.went_wrong.clear();
    }

    fn asked(&mut self, s: &Schedule, at: u64, arrival: u64) {
        if !self
            .waiting
            .as_ref()
            .is_some_and(|w| w.attempt == 0 && w.causes.contains(&Cause::Person))
        {
            self.push(s, at, arrival, Cause::Person, 0);
        }
        if let Some(w) = &mut self.waiting {
            w.due_ms = at;
        }
    }

    fn push(&mut self, s: &Schedule, at: u64, arrival: u64, cause: Cause, attempt: u8) {
        if s.overlap == Overlap::Skip && !self.active.is_empty() {
            return;
        }
        let delay = if attempt > 0 {
            1_800_000 << (attempt - 1).min(3)
        } else {
            s.debounce_ms
        };
        let due = at.saturating_add(delay);
        if let Some(w) = &mut self.waiting {
            if attempt == 0 {
                w.due_ms = due;
                w.attempt = 0;
            } else if w.attempt != 0 {
                w.due_ms = w.due_ms.min(due);
                w.attempt = w.attempt.max(attempt);
            }
            w.causes.push(cause);
            let mut times = w.causes.iter().filter(|c| matches!(c, Cause::Time(_)));
            if times.clone().count() > TIMES {
                let oldest = times.next().cloned();
                w.causes.retain(|c| Some(c) != oldest.as_ref());
            }
        } else {
            self.waiting = Some(Waiting {
                due_ms: due,
                arrival,
                attempt,
                causes: vec![cause],
                payload: None,
            });
        }
    }

    fn matched(&mut self, s: &Schedule, at: u64, arrival: u64, payload: &Payload) {
        let cause = Cause::Signal(payload.event.id.clone());
        if self
            .waiting
            .as_ref()
            .is_some_and(|w| w.causes.contains(&cause))
            || (s.overlap == Overlap::Skip && !self.active.is_empty())
        {
            return;
        }
        self.push(s, at, arrival, cause, 0);
        if let Some(waiting) = &mut self.waiting {
            waiting.payload = Some(Box::new(payload.clone()));
        }
    }

    fn retry(
        &mut self,
        s: &Schedule,
        at: u64,
        arrival: u64,
        id: u64,
        attempt: u8,
        input: Option<Waiting>,
    ) {
        self.push(s, at, arrival, Cause::Retry(id), attempt + 1);
        if let (Some(w), Some(previous)) = (&mut self.waiting, input) {
            if w.payload.is_none() {
                w.payload = previous.payload;
            }
            for cause in previous.causes {
                if !w.causes.contains(&cause) {
                    w.causes.push(cause);
                }
            }
        }
    }

    pub(super) fn ready(&self, s: &Schedule) -> Option<u64> {
        let w = self.waiting.as_ref()?;
        if s.overlap != Overlap::Allow && !self.active.is_empty() {
            return None;
        }
        Some(w.due_ms.max(self.limited_until(s).unwrap_or(0)))
    }

    /// When the start limit next allows a start, once it has been reached.
    pub(super) fn limited_until(&self, s: &Schedule) -> Option<u64> {
        let limit = s.limit?;
        let index = self.starts.len().checked_sub(limit.count as usize)?;
        self.starts
            .get(index)
            .map(|t| t.at_ms.saturating_add(limit.period_ms))
    }

    fn start(&mut self, s: &Schedule, at: u64, name: &str, id: u64) -> Option<Run> {
        if self.ready(s)? > at {
            return None;
        }
        let input = self.waiting.take()?;
        self.waits = None;
        let mut work = s.work.clone();
        if let Some(target) = self.target.clone() {
            work.options
                .insert("machine".into(), target.machine.0.into());
        }
        if let Some(limit) = s.limit {
            while self
                .starts
                .front()
                .is_some_and(|t| t.at_ms.saturating_add(limit.period_ms) <= at)
            {
                self.starts.pop_front();
            }
            self.starts.push_back(Start { id, at_ms: at });
        }
        if input.payload.is_some() && input.attempt < s.retries {
            self.retry_inputs.insert(id, input.clone());
        }
        self.active.insert(id, input.attempt);
        if !matches!(self.problem, Some(Problem::Exhausted(_))) {
            self.problem = None;
        }
        Some(Run {
            name: name.into(),
            id,
            input,
            work,
        })
    }
}

impl Queue {
    /// Whether a person turned the named schedule off.
    pub fn off(&self, name: &str) -> bool {
        self.switches.get(name).is_some_and(|s| s.off)
    }

    pub(super) fn apply(
        &mut self,
        definitions: &super::Plan,
        name: &str,
        at: u64,
        change: &Change,
    ) -> Option<Run> {
        match change {
            Change::Removed => {
                self.entries.remove(name);
                return None;
            }
            Change::Enabled { key, next } => {
                if !self
                    .entries
                    .get(name)
                    .is_some_and(|e| e.key == *key && !e.dormant)
                {
                    let old = self.entries.remove(name);
                    let mut entry = Entry::activated(key, self.serial, old);
                    entry.next = *next;
                    self.entries.insert(name.into(), entry);
                }
                return None;
            }
            Change::Switched { off } => {
                let switch = self.switches.entry(name.into()).or_default();
                switch.off = *off;
                switch.revision += 1;
                if *off && let Some(e) = self.entries.get_mut(name) {
                    e.sleep();
                }
                return None;
            }
            Change::Made { .. }
            | Change::Sending { .. }
            | Change::Sent { .. }
            | Change::Pruned { .. } => return None,
            Change::IssueSent { tracker, sent } => {
                let opened = self.opened.entry(name.into()).or_default();
                opened.entry(tracker.clone()).or_default().sent = Some(sent.clone());
                return None;
            }
            Change::IssueSettled { tracker, run, key } => {
                if let Some(opened) = self
                    .opened
                    .get_mut(name)
                    .and_then(|o| o.get_mut(tracker))
                    .filter(|o| o.sent.as_ref().is_some_and(|s| s.run == *run))
                {
                    opened.sent = None;
                    if key.is_some() {
                        opened.last.clone_from(key);
                    }
                }
                return None;
            }
            _ => {}
        }
        let def = definitions.entries.get(name)?;
        let s = &def.schedule;
        let e = self.entries.get_mut(name).filter(|e| e.key == def.key)?;
        let arrival = self.serial.saturating_add(1);
        if e.dormant && !matches!(change, Change::Finished { .. }) {
            return None;
        }
        match change {
            Change::Elapsed {
                previous,
                next,
                missed,
                ready,
            } => {
                if e.next != Some(*previous) {
                    return None;
                }
                e.next = *next;
                if missed.is_some() {
                    e.missed = *missed;
                    e.went_bad(arrival, s.work.keep());
                }
                if let Some(t) = ready {
                    e.push(s, at, arrival, Cause::Time(*t), 0);
                }
            }
            Change::Triggered { cause } => e.push(s, at, arrival, cause.clone(), 0),
            Change::Asked => e.asked(s, at, arrival),
            Change::Matched { payload } => e.matched(s, at, arrival, payload),
            Change::Requested { id } => {
                if *id != arrival {
                    return None;
                }
                let run = e.start(s, at, name, *id)?;
                self.serial = *id;
                return Some(run);
            }
            Change::Finished { id, result } => {
                let attempt = e.active.remove(id)?;
                if matches!(result, ResultOfRun::Passed | ResultOfRun::Skipped(_)) {
                    e.went_right(*id);
                } else {
                    e.went_bad(*id, s.work.keep());
                }
                let input = e.retry_inputs.remove(id);
                let passed = match result {
                    ResultOfRun::Unavailable | ResultOfRun::Refused(_) => {
                        e.starts.retain(|start| start.id != *id);
                        e.problem = Some(if let ResultOfRun::Refused(why) = result {
                            Problem::Refused(why.clone())
                        } else {
                            Problem::Unavailable
                        });
                        return None;
                    }
                    ResultOfRun::Passed | ResultOfRun::Skipped(_) => {
                        if *result != ResultOfRun::Passed {
                            e.starts.retain(|start| start.id != *id);
                        }
                        e.problem = None;
                        if e.waiting.as_ref().is_some_and(|w| w.attempt > 0) {
                            e.waiting = None;
                        }
                        true
                    }
                    ResultOfRun::Failed(why) => {
                        if attempt < s.retries && !e.dormant && *id > e.activated_after {
                            e.retry(s, at, arrival, *id, attempt, input);
                        } else {
                            e.problem = Some(Problem::Exhausted(why.clone()));
                        }
                        false
                    }
                };
                for (child, d) in &definitions.entries {
                    if matches!(&d.schedule.timing,Timing::After(n) if n==name)
                        && let Some(next) = self
                            .entries
                            .get_mut(child)
                            .filter(|v| v.key == d.key && !v.dormant)
                    {
                        next.push(
                            &d.schedule,
                            at,
                            arrival,
                            Cause::After {
                                name: name.into(),
                                run: *id,
                                passed,
                            },
                            0,
                        );
                    }
                }
            }
            Change::Placed { target } => {
                e.target = Some(*target.clone());
                return None;
            }
            Change::Waits { why } => {
                e.waits = e.waiting.is_some().then(|| why.clone());
                return None;
            }
            Change::Execution(_)
            | Change::Enabled { .. }
            | Change::Switched { .. }
            | Change::Removed
            | Change::Made { .. }
            | Change::Sending { .. }
            | Change::Sent { .. }
            | Change::Pruned { .. }
            | Change::IssueSent { .. }
            | Change::IssueSettled { .. }
            | Change::Milestones { .. } => unreachable!(),
        }
        self.serial = arrival;
        None
    }
}
