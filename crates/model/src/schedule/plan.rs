use super::{Alarm, Change, Missed, Schedule, Tick};
use crate::{Event, ids::ProjectId};
use jiff::tz::TimeZone;
use std::collections::{BTreeMap, BTreeSet};

/// Ends the key of a line for a run that waits.
pub const WAITING: &str = ", waiting";

pub type ZoneRequest = BTreeMap<String, BTreeSet<String>>;
pub type Resolved = BTreeMap<String, Result<TimeZone, String>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Definition {
    pub key: String,
    pub schedule: Schedule,
    pub personal: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plan {
    pub entries: BTreeMap<String, Definition>,
    /// Definitions their own file disables.
    pub disabled: BTreeMap<String, Definition>,
    pub problems: Vec<String>,
}

impl Plan {
    /// A definition by name, and whether its file enables it.
    pub fn named(&self, name: &str) -> Option<(&Definition, bool)> {
        let on = self.entries.get(name).map(|d| (d, true));
        on.or_else(|| self.disabled.get(name).map(|d| (d, false)))
    }

    /// Every definition in name order, and whether its file enables it.
    pub fn all(&self) -> Vec<(&String, &Definition, bool)> {
        let on = self.entries.iter().map(|(name, d)| (name, d, true));
        let mut all: Vec<_> = on
            .chain(self.disabled.iter().map(|(name, d)| (name, d, false)))
            .collect();
        all.sort_by_key(|(name, ..)| *name);
        all
    }

    /// What is wrong with the definitions.
    pub fn problems(&self) -> &[String] {
        &self.problems
    }
}

impl Definition {
    pub fn zone(&self, resolved: &Resolved) -> Option<TimeZone> {
        if self.schedule.zone == "UTC" {
            return Some(TimeZone::UTC);
        }
        resolved.get(&self.schedule.zone)?.as_ref().ok().cloned()
    }
    fn alarm(&self, project: &ProjectId, name: &str, tick: Tick) -> Alarm {
        use sha2::{Digest, Sha256};
        let jitter = self.schedule.jitter_ms;
        let delay = if jitter == 0 {
            0
        } else {
            let bytes = Sha256::digest(format!("{project}\0{name}\0{}", tick.nominal_ms));
            u64::from_be_bytes(bytes[..8].try_into().unwrap()) % jitter.saturating_add(1)
        };
        let time = tick.nominal_ms.saturating_add(delay);
        Alarm {
            tick,
            wake_ms: tick
                .closes_ms
                .map_or(time, |end| time.min(end.saturating_sub(1))),
        }
    }
    pub fn initial(
        &self,
        project: &ProjectId,
        name: &str,
        zone: &TimeZone,
        now: u64,
    ) -> Option<Alarm> {
        let tick = self.schedule.timing.next(zone, now, true)?;
        Some(if tick.nominal_ms < now {
            Alarm { tick, wake_ms: now }
        } else {
            self.alarm(project, name, tick)
        })
    }
    pub fn elapsed(
        &self,
        project: &ProjectId,
        name: &str,
        zone: &TimeZone,
        previous: Alarm,
        now: u64,
    ) -> Change {
        let mut current = previous;
        let mut missed: Option<Missed> = None;
        let mut ready = None;
        let next = loop {
            let mut nominal = current.tick.nominal_ms;
            let eligible = current.tick.closes_ms.map_or_else(
                || now.saturating_sub(current.wake_ms) < 300_000,
                |end| now < end,
            );
            if eligible {
                ready = Some(nominal);
            } else {
                let m = missed.get_or_insert(Missed {
                    first_ms: nominal,
                    last_ms: nominal,
                    count: 0,
                });
                if let Some((extra, last)) = self.schedule.timing.expired_day(zone, nominal, now) {
                    m.count += extra;
                    nominal = last;
                }
                m.last_ms = nominal;
                m.count += 1;
            }
            let Some(tick) = self
                .schedule
                .timing
                .next(zone, nominal.saturating_add(1), false)
            else {
                break None;
            };
            if tick.nominal_ms > now {
                break Some(self.alarm(project, name, tick));
            }
            current = Alarm {
                tick,
                wake_ms: tick.nominal_ms,
            };
        };
        Change::Elapsed {
            previous,
            next,
            missed,
            ready,
        }
    }
}

/// Ends the key of a problem that says how a schedule's last run went.
pub const LAST_RUN: &str = ", last run";

pub fn event(project: &ProjectId, name: &str, change: Change) -> Event {
    Event::ScheduleChanged {
        project: project.clone(),
        name: name.to_owned(),
        change: Box::new(change),
    }
}
