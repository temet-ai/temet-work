use super::{Overlap, Schedule, Tick, Timing, Work};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Queue {
    pub serial: u64,
    pub entries: BTreeMap<String, Entry>,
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub due_ms: u64,
    pub arrival: u64,
    pub attempt: u8,
    pub causes: Vec<Cause>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub name: String,
    pub id: u64,
    pub input: Waiting,
    pub work: Work,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub key: String,
    pub next: Option<Alarm>,
    pub waiting: Option<Waiting>,
    pub active: BTreeMap<u64, u8>,
    pub starts: VecDeque<Start>,
    pub missed: Option<Missed>,
    pub problem: Option<Problem>,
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
    Failed(Diagnostic),
    Refused(Diagnostic),
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Change {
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
    Requested {
        id: u64,
    },
    Finished {
        id: u64,
        result: ResultOfRun,
    },
}

impl Entry {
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
        } else {
            self.waiting = Some(Waiting {
                due_ms: due,
                arrival,
                attempt,
                causes: vec![cause],
            });
        }
    }

    pub(super) fn ready(&self, s: &Schedule) -> Option<u64> {
        let w = self.waiting.as_ref()?;
        if s.overlap != Overlap::Allow && !self.active.is_empty() {
            return None;
        }
        let limit = s.limit.and_then(|limit| {
            let index = self.starts.len().checked_sub(limit.count as usize)?;
            self.starts
                .get(index)
                .map(|t| t.at_ms.saturating_add(limit.period_ms))
        });
        Some(w.due_ms.max(limit.unwrap_or(0)))
    }

    fn start(&mut self, s: &Schedule, at: u64, name: &str, id: u64) -> Option<Run> {
        if self.ready(s)? > at {
            return None;
        }
        let input = self.waiting.take()?;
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
        self.active.insert(id, input.attempt);
        if !matches!(self.problem, Some(Problem::Exhausted(_))) {
            self.problem = None;
        }
        Some(Run {
            name: name.into(),
            id,
            input,
            work: s.work.clone(),
        })
    }
}

impl Queue {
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
                if !self.entries.get(name).is_some_and(|e| e.key == *key) {
                    self.entries.insert(
                        name.into(),
                        Entry {
                            key: key.clone(),
                            next: *next,
                            ..Entry::default()
                        },
                    );
                }
                return None;
            }
            _ => {}
        }
        let def = definitions.entries.get(name)?;
        let s = &def.schedule;
        let e = self.entries.get_mut(name).filter(|e| e.key == def.key)?;
        let arrival = self.serial.saturating_add(1);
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
                }
                if let Some(t) = ready {
                    e.push(s, at, arrival, Cause::Time(*t), 0);
                }
            }
            Change::Triggered { cause } => e.push(s, at, arrival, cause.clone(), 0),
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
                    ResultOfRun::Passed => {
                        e.problem = None;
                        if e.waiting.as_ref().is_some_and(|w| w.attempt > 0) {
                            e.waiting = None;
                        }
                        true
                    }
                    ResultOfRun::Failed(why) => {
                        if attempt < s.retries {
                            e.push(s, at, arrival, Cause::Retry(*id), attempt + 1);
                        } else {
                            e.problem = Some(Problem::Exhausted(why.clone()));
                        }
                        false
                    }
                };
                for (child, d) in &definitions.entries {
                    if matches!(&d.schedule.timing,Timing::After(n) if n==name)
                        && let Some(next) = self.entries.get_mut(child).filter(|v| v.key == d.key)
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
            Change::Enabled { .. } | Change::Removed => unreachable!(),
        }
        self.serial = arrival;
        None
    }
}
