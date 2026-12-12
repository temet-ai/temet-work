//! The daemon's health readings: counts over a sliding window of what it was asked
//! and did, each against a budget. A reading over its budget opens a problem, which
//! clears once the reading is back within it.

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};

use serde::{Deserialize, Serialize};

use crate::command::Command;
use crate::event::Event;
use crate::starts::Restarts;

/// What the key of each health problem starts with.
pub const KEY: &str = "health: ";

/// The key of each problem a client reports with `report_problem`.
pub const CLIENT_KEY: &str = "client: ";

/// How long a client's problem stays without being reported again.
pub const CLIENT_TERM_MS: u64 = 30 * 60_000;

/// How long a problem stays open at least, so a reading near its budget does not flap.
pub const HOLD_MS: u64 = 10 * 60_000;

/// How long a lapsed lease nobody takes again stays a problem.
pub const LAPSED_TERM_MS: u64 = 60 * 60_000;

/// The most sources one measure keeps counts for.
const SOURCES: usize = 2_000;

const MINUTE: u64 = 60_000;

/// The budget of each reading, as the machine file's `[health]` table may set them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Budgets {
    /// Requests that change something, of one kind for one project, in an hour.
    pub requests_per_hour: u64,
    /// Refused requests of one kind for one project in an hour.
    pub refused_per_hour: u64,
    /// Writes of one record in an hour.
    pub record_writes_per_hour: u64,
    /// Writes of one record in an hour that left its body as it was.
    pub unchanged_writes_per_hour: u64,
    /// New holders of one lease in an hour.
    pub lease_takes_per_hour: u64,
    /// Percent of the last 10 minutes the daemon's loop was busy.
    pub loop_busy_percent: u64,
    /// Percent of the last 10 minutes the loop spent building the view.
    pub view_percent: u64,
    /// Views built in the last 10 minutes.
    pub views_per_10_minutes: u64,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            requests_per_hour: 600,
            refused_per_hour: 30,
            record_writes_per_hour: 60,
            unchanged_writes_per_hour: 10,
            lease_takes_per_hour: 30,
            loop_busy_percent: 20,
            view_percent: 5,
            views_per_10_minutes: 600,
        }
    }
}

/// What a reading counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Measure {
    /// Requests that change something, of one kind for one project.
    Requests,
    /// Refused requests of one kind for one project.
    Refused,
    /// Writes of one record.
    RecordWrites,
    /// Writes of one record that left its body as it was.
    UnchangedWrites,
    /// New holders of one lease.
    LeaseTakes,
    /// Time the loop was busy, in milliseconds.
    LoopBusy,
    /// Time the loop spent building views, in milliseconds.
    ViewTime,
    /// Views built.
    Views,
}

impl Measure {
    /// Every measure, in the order readings list them.
    pub const ALL: [Measure; 8] = [
        Self::Requests,
        Self::Refused,
        Self::RecordWrites,
        Self::UnchangedWrites,
        Self::LeaseTakes,
        Self::LoopBusy,
        Self::ViewTime,
        Self::Views,
    ];

    /// The minutes its window spans.
    fn minutes(self) -> u64 {
        match self {
            Self::LoopBusy | Self::ViewTime | Self::Views => 10,
            _ => 60,
        }
    }

    /// Its name in a reading and a problem's key.
    pub fn name(self) -> &'static str {
        match self {
            Self::Requests => "change requests",
            Self::Refused => "refused requests",
            Self::RecordWrites => "record writes",
            Self::UnchangedWrites => "unchanged record writes",
            Self::LeaseTakes => "lease takes",
            Self::LoopBusy => "loop busy",
            Self::ViewTime => "view building",
            Self::Views => "views built",
        }
    }

    /// The budget `budgets` gives it, in its reading's unit.
    fn budget(self, budgets: &Budgets) -> u64 {
        match self {
            Self::Requests => budgets.requests_per_hour,
            Self::Refused => budgets.refused_per_hour,
            Self::RecordWrites => budgets.record_writes_per_hour,
            Self::UnchangedWrites => budgets.unchanged_writes_per_hour,
            Self::LeaseTakes => budgets.lease_takes_per_hour,
            Self::LoopBusy => budgets.loop_busy_percent,
            Self::ViewTime => budgets.view_percent,
            Self::Views => budgets.views_per_10_minutes,
        }
    }

    /// The reading of a window's `sum`: a percent of the window for a time, else the count.
    fn value(self, sum: u64) -> u64 {
        match self {
            Self::LoopBusy | Self::ViewTime => sum * 100 / (self.minutes() * MINUTE),
            _ => sum,
        }
    }

    /// The reading's value with its unit, over its window.
    fn said(self, value: u64) -> String {
        match self {
            Self::LoopBusy | Self::ViewTime => {
                format!("{value}% of the last {} minutes", self.minutes())
            }
            _ if self.minutes() == 60 => format!("{value} in the last hour"),
            _ => format!("{value} in the last {} minutes", self.minutes()),
        }
    }
}

/// One reading against its budget.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reading {
    /// What it counts.
    pub what: String,
    /// Where it comes from: a project and a command, a record, a lease; empty for the loop.
    pub source: String,
    /// Its value.
    pub value: u64,
    /// Its budget.
    pub budget: u64,
    /// The window it is over, in words.
    pub window: String,
    /// Whether it is over its budget.
    pub over: bool,
}

/// Counts per minute over the last hour.
#[derive(Clone, Debug)]
struct Minutes {
    last: u64,
    counts: [u64; 60],
}

impl Default for Minutes {
    fn default() -> Self {
        Self {
            last: 0,
            counts: [0; 60],
        }
    }
}

impl Minutes {
    fn roll(&mut self, minute: u64) {
        if minute <= self.last {
            return;
        }
        let gap = (minute - self.last).min(60);
        for m in 1..=gap {
            self.counts[((self.last + m) % 60) as usize] = 0;
        }
        self.last = minute;
    }

    fn add(&mut self, now_ms: u64, n: u64) {
        let minute = now_ms / MINUTE;
        self.roll(minute);
        if minute + 60 > self.last {
            self.counts[(minute % 60) as usize] += n;
        }
    }

    fn sum(&self, now_ms: u64, minutes: u64) -> u64 {
        let now = now_ms / MINUTE;
        (0..minutes.min(60))
            .filter_map(|back| now.checked_sub(back))
            .filter(|m| *m <= self.last && m + 60 > self.last)
            .map(|m| self.counts[(m % 60) as usize])
            .sum()
    }
}

/// A problem that is open, with its line as it was when it opened.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Open {
    line: String,
    since_ms: u64,
}

/// What [`Health::update`] opened and cleared.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changed {
    /// The problems that opened, by key, with their lines.
    pub opened: Vec<(String, String)>,
    /// The problems that cleared, by key, with what each reads now.
    pub cleared: Vec<(String, String)>,
}

/// The daemon's readings, the problems they opened, and the problems clients report.
#[derive(Clone, Debug, Default)]
pub struct Health {
    budgets: Budgets,
    counts: BTreeMap<Measure, BTreeMap<String, Minutes>>,
    bodies: BTreeMap<String, u64>,
    restarts: Option<Restarts>,
    lapsed: BTreeMap<String, u64>,
    client: BTreeMap<String, (String, u64)>,
    open: BTreeMap<String, Open>,
}

impl Health {
    /// Readings against `budgets`.
    pub fn new(budgets: Budgets) -> Self {
        Self {
            budgets,
            ..Self::default()
        }
    }

    /// Changes the budgets; open problems stay until their readings are within the new ones.
    pub fn set_budgets(&mut self, budgets: Budgets) {
        self.budgets = budgets;
    }

    /// The budgets in force.
    pub fn budgets(&self) -> &Budgets {
        &self.budgets
    }

    fn count(&mut self, now_ms: u64, measure: Measure, source: String, n: u64) {
        let sources = self.counts.entry(measure).or_default();
        if !sources.contains_key(&source) && sources.len() >= SOURCES {
            sources.retain(|_, m| m.sum(now_ms, measure.minutes()) > 0);
            if sources.len() >= SOURCES {
                return;
            }
        }
        sources.entry(source).or_default().add(now_ms, n);
    }

    /// Counts a request for `command`, refused or not, by its kind and project.
    pub fn command(&mut self, now_ms: u64, command: &Command, refused: bool) {
        let source = match project_of(command) {
            Some(project) if !project.is_empty() => format!("{} of {project}", command.name()),
            _ => command.name().to_string(),
        };
        if command.changes() {
            self.count(now_ms, Measure::Requests, source.clone(), 1);
        }
        if refused {
            self.count(now_ms, Measure::Refused, source, 1);
            return;
        }
        if let Command::SetRecord {
            project,
            kind,
            key,
            body,
            ..
        } = command
        {
            let record = format!("{kind}/{key} of {project}");
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            body.to_string().hash(&mut hasher);
            let digest = hasher.finish();
            if self.bodies.insert(record.clone(), digest) == Some(digest) {
                self.count(now_ms, Measure::UnchangedWrites, record.clone(), 1);
            }
            if self.bodies.len() > SOURCES {
                self.bodies.clear();
            }
            self.count(now_ms, Measure::RecordWrites, record, 1);
        }
    }

    /// Takes in the events of a batch: the leases taken, given and lapsed.
    pub fn events(&mut self, now_ms: u64, events: &[(u64, Event)]) {
        for (_, event) in events {
            match event {
                Event::LeaseTaken { lease } => {
                    let name = format!("{} of {}", lease.named(), lease.project);
                    self.lapsed.remove(&name);
                    self.count(now_ms, Measure::LeaseTakes, name, 1);
                }
                Event::LeaseGiven { lease } => {
                    self.lapsed
                        .remove(&format!("{} of {}", lease.named(), lease.project));
                }
                Event::LeaseLapsed { lease } => {
                    if self.lapsed.len() >= SOURCES
                        && let Some(oldest) = self
                            .lapsed
                            .iter()
                            .min_by_key(|(_, at)| **at)
                            .map(|(k, _)| k.clone())
                    {
                        self.lapsed.remove(&oldest);
                    }
                    self.lapsed
                        .insert(format!("{} of {}", lease.named(), lease.project), now_ms);
                }
                _ => {}
            }
        }
    }

    /// Counts `ms` the loop was busy.
    pub fn busy(&mut self, now_ms: u64, ms: u64) {
        self.count(now_ms, Measure::LoopBusy, String::new(), ms);
    }

    /// Counts a view built in `ms`.
    pub fn view_built(&mut self, now_ms: u64, ms: u64) {
        self.count(now_ms, Measure::ViewTime, String::new(), ms);
        self.count(now_ms, Measure::Views, String::new(), 1);
    }

    /// What the daemon's start records said when it started.
    pub fn set_restarts(&mut self, restarts: Restarts) {
        self.restarts = Some(restarts);
    }

    /// Sets or clears the problem a client reports under `key` for `project`.
    pub fn report(&mut self, now_ms: u64, project: &str, key: &str, line: Option<&str>) {
        let key = format!("{CLIENT_KEY}{project} {key}");
        match line {
            Some(line) => {
                self.client.insert(key, (line.to_string(), now_ms));
            }
            None => {
                self.client.remove(&key);
            }
        }
    }

    /// Every reading with a count in its window, the loop's always, against its budget.
    pub fn readings(&self, now_ms: u64) -> Vec<Reading> {
        let mut out = Vec::new();
        for measure in Measure::ALL {
            let budget = measure.budget(&self.budgets);
            let loop_reading = matches!(
                measure,
                Measure::LoopBusy | Measure::ViewTime | Measure::Views
            );
            let empty = BTreeMap::new();
            let sources = self.counts.get(&measure).unwrap_or(&empty);
            let mut found: Vec<Reading> = sources
                .iter()
                .map(|(source, m)| (source, measure.value(m.sum(now_ms, measure.minutes()))))
                .filter(|(_, value)| *value > 0)
                .map(|(source, value)| reading(measure, source, value, budget))
                .collect();
            if loop_reading && found.is_empty() {
                found.push(reading(measure, "", 0, budget));
            }
            found.sort_by(|a, b| b.value.cmp(&a.value).then(a.source.cmp(&b.source)));
            out.extend(found);
        }
        if let Some(r) = &self.restarts {
            out.push(Reading {
                what: "daemon starts".into(),
                source: String::new(),
                value: r.starts as u64,
                budget: crate::starts::BUDGET as u64,
                window: format!(
                    "in the {} minutes before this start",
                    crate::starts::WINDOW_MS / MINUTE
                ),
                over: restarting(r, now_ms),
            });
        }
        out
    }

    /// The problems over budget now, by key, with the line each would open with.
    fn over_now(&self, now_ms: u64) -> BTreeMap<String, String> {
        let mut out: BTreeMap<String, String> = self
            .readings(now_ms)
            .into_iter()
            .filter(|r| r.over && r.what != "daemon starts")
            .map(|r| {
                let key = format!("{KEY}{} {}", r.what, r.source)
                    .trim_end()
                    .to_string();
                let line = format!("{} {}, budget {}", r.what, r.window, r.budget);
                (key, line)
            })
            .collect();
        if let Some(r) = self.restarts.as_ref().filter(|r| restarting(r, now_ms)) {
            out.insert(format!("{KEY}daemon starts"), r.text());
        }
        for (name, at) in &self.lapsed {
            out.insert(
                format!("{KEY}lease lapsed {name}"),
                format!(
                    "the lease {name} lapsed {} minutes ago: its holder stopped renewing it and \
                     did not give it back, and no one has taken it since",
                    now_ms.saturating_sub(*at) / MINUTE
                ),
            );
        }
        for (key, (line, at)) in &self.client {
            if now_ms.saturating_sub(*at) <= CLIENT_TERM_MS {
                out.insert(key.clone(), line.clone());
            }
        }
        out
    }

    /// Opens a problem for each reading that went over its budget, and clears each open
    /// one whose reading is back within it and that has been open [`HOLD_MS`].
    pub fn update(&mut self, now_ms: u64) -> Changed {
        self.client
            .retain(|_, (_, at)| now_ms.saturating_sub(*at) <= CLIENT_TERM_MS);
        self.lapsed
            .retain(|_, at| now_ms.saturating_sub(*at) < LAPSED_TERM_MS);
        let over = self.over_now(now_ms);
        let mut changed = Changed::default();
        let cleared: Vec<String> = self
            .open
            .iter()
            .filter(|(key, open)| {
                !over.contains_key(*key)
                    && (key.starts_with(CLIENT_KEY)
                        || now_ms.saturating_sub(open.since_ms) >= HOLD_MS)
            })
            .map(|(key, _)| key.clone())
            .collect();
        for key in cleared {
            self.open.remove(&key);
            changed
                .cleared
                .push((key.clone(), self.now_said(now_ms, &key)));
        }
        for (key, line) in over {
            let reported = key.starts_with(CLIENT_KEY);
            match self.open.get_mut(&key) {
                Some(open) if reported && open.line != line => open.line = line,
                Some(_) => {}
                None => {
                    changed.opened.push((key.clone(), line.clone()));
                    self.open.insert(
                        key,
                        Open {
                            line,
                            since_ms: now_ms,
                        },
                    );
                }
            }
        }
        changed
    }

    /// What the reading behind `key` says now, for the line logged as it clears.
    fn now_said(&self, now_ms: u64, key: &str) -> String {
        self.readings(now_ms)
            .into_iter()
            .find(|r| format!("{KEY}{} {}", r.what, r.source).trim_end() == key)
            .map(|r| format!("{} {}, budget {}", r.what, r.window, r.budget))
            .unwrap_or_else(|| "no longer reported".into())
    }

    /// The open problems, by key, each with its line as it opened.
    pub fn problems(&self) -> BTreeMap<String, String> {
        self.open
            .iter()
            .map(|(k, o)| (k.clone(), o.line.clone()))
            .collect()
    }
}

/// Whether the start records say the daemon restarted over and over, until
/// [`crate::starts::WINDOW_MS`] after its last start.
fn restarting(r: &Restarts, now_ms: u64) -> bool {
    r.over()
        && r.last_start_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < crate::starts::WINDOW_MS)
}

/// A reading of `measure` from `source`.
fn reading(measure: Measure, source: &str, value: u64, budget: u64) -> Reading {
    Reading {
        what: measure.name().into(),
        source: source.into(),
        value,
        budget,
        window: measure.said(value),
        over: value > budget,
    }
}

/// The project `command` names, when it names one.
fn project_of(command: &Command) -> Option<String> {
    match command {
        Command::Order { project, .. }
        | Command::SetRecord { project, .. }
        | Command::RemoveRecord { project, .. }
        | Command::Records { project, .. }
        | Command::KeepText { project, .. }
        | Command::Text { project, .. }
        | Command::TakeLease { project, .. }
        | Command::RenewLease { project, .. }
        | Command::GiveLease { project, .. }
        | Command::Leases { project, .. }
        | Command::ReportProblem { project, .. } => Some(project.0.clone()),
        command => command.issue().map(|i| i.project.0.clone()),
    }
}

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;

/// The readings as `temet-work health` prints them, one line each, `FAIL` first on those over.
pub fn text(readings: &[Reading]) -> String {
    readings
        .iter()
        .map(|r| {
            let mark = if r.over { "FAIL" } else { "ok  " };
            let from = if r.source.is_empty() {
                String::new()
            } else {
                format!(" {}", r.source)
            };
            format!(
                "{mark}  {}{from}: {}, budget {}\n",
                r.what, r.window, r.budget
            )
        })
        .collect()
}
