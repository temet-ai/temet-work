//! Project changes, the observations behind them and a cursor over committed changes.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ids::ProjectId;
use crate::{Event, Stream, World};

pub const PAGE: usize = 100;
pub const COMMITS: usize = 100;

/// The part of a change clients can filter by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Push,
    PullOpened,
    Merged,
    PullClosed,
    Opened,
    Closed,
    Reopened,
    Labelled,
    CheckPassed,
    CheckFailed,
    LowDisk,
}

impl Kind {
    pub fn parse(name: &str) -> Result<Self, String> {
        serde_json::from_value(Value::String(name.into()))
            .map_err(|_| format!("unknown change kind {name}"))
    }

    pub fn name(self) -> String {
        serde_json::to_value(self)
            .expect("kind")
            .as_str()
            .expect("name")
            .to_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Channel,
    Read,
    Person,
    Machine,
}

/// A branch move. The endpoints describe the range even when its commit list is partial.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Push {
    pub branch: String,
    pub before: String,
    pub after: String,
    #[serde(default)]
    pub commits: Vec<String>,
    #[serde(default)]
    pub complete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub branch: String,
    pub head: String,
    pub name: String,
    pub run: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ticket {
    pub number: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
}

/// The fields retained for each public kind.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Detail {
    Push(Push),
    PullOpened {
        number: String,
    },
    Merged {
        number: String,
        /// The branch it merged from, when the code host names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        branch: Option<String>,
    },
    PullClosed {
        number: String,
    },
    Opened(Ticket),
    Closed(Ticket),
    Reopened(Ticket),
    Labelled {
        number: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        milestone: Option<String>,
    },
    CheckPassed(Check),
    CheckFailed(Check),
    LowDisk {
        machine: crate::ids::MachineId,
        free_bytes: u64,
        disk_free_min: u64,
    },
}

pub fn commit(id: &str) -> bool {
    matches!(id.len(), 40 | 64) && id.bytes().all(|b| b.is_ascii_hexdigit())
}

fn bounded(field: &str) -> bool {
    !field.trim().is_empty() && field.len() <= 256 && !field.chars().any(char::is_control)
}

pub(crate) fn number(key: &str) -> bool {
    bounded(key)
        && key != "0"
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl Detail {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Push(_) => Kind::Push,
            Self::PullOpened { .. } => Kind::PullOpened,
            Self::Merged { .. } => Kind::Merged,
            Self::PullClosed { .. } => Kind::PullClosed,
            Self::Opened(_) => Kind::Opened,
            Self::Closed(_) => Kind::Closed,
            Self::Reopened(_) => Kind::Reopened,
            Self::Labelled { .. } => Kind::Labelled,
            Self::CheckPassed(_) => Kind::CheckPassed,
            Self::CheckFailed(_) => Kind::CheckFailed,
            Self::LowDisk { .. } => Kind::LowDisk,
        }
    }

    /// The issue, or with true the pull request, it happened to.
    pub fn subject(&self) -> Option<(bool, &str)> {
        match self {
            Self::PullOpened { number }
            | Self::Merged { number, .. }
            | Self::PullClosed { number } => Some((true, number)),
            Self::Opened(t) | Self::Closed(t) | Self::Reopened(t) => Some((false, &t.number)),
            Self::Labelled { number, .. } => Some((false, number)),
            Self::Push(_) | Self::CheckPassed(_) | Self::CheckFailed(_) | Self::LowDisk { .. } => {
                None
            }
        }
    }

    pub fn parse(kind: &str, fields: &[String]) -> Result<Self, String> {
        let detail = Self::sample(kind, fields)?;
        detail.validate()?;
        Ok(detail)
    }

    /// A change to test a schedule with, which may be one only a machine can report.
    pub fn sample(kind: &str, fields: &[String]) -> Result<Self, String> {
        Kind::parse(kind)?;
        let mut args = serde_json::Map::new();
        args.insert("kind".into(), Value::String(kind.to_owned()));
        for field in fields {
            let (name, value) = field
                .split_once('=')
                .ok_or_else(|| format!("a change field is KEY=VALUE, not {field}"))?;
            let typed = match name {
                "free_bytes" | "disk_free_min" => value.parse::<u64>().ok().map(Value::from),
                "complete" => value.parse::<bool>().ok().map(Value::from),
                _ => None,
            };
            let typed = typed.unwrap_or_else(|| Value::String(value.to_owned()));
            if args.insert(name.to_owned(), typed).is_some() {
                return Err(format!("duplicate field {name}"));
            }
        }
        let detail: Self = serde_json::from_value(Value::Object(args))
            .map_err(|e| format!("invalid {kind} fields: {e}"))?;
        match detail {
            Self::LowDisk { .. } => Ok(detail),
            _ => detail.validate().map(|()| detail),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        let valid = match self {
            Self::LowDisk { .. } => return Err("only a disk reading can emit low_disk".into()),
            Self::Push(p) => {
                bounded(&p.branch)
                    && !p.branch.starts_with("refs/")
                    && p.before != p.after
                    && commit(&p.before)
                    && commit(&p.after)
                    && !p.after.bytes().all(|b| b == b'0')
                    && p.commits.len() <= COMMITS
                    && p.commits.iter().all(|id| commit(id))
            }
            Self::CheckPassed(c) | Self::CheckFailed(c) => {
                bounded(&c.branch) && bounded(&c.name) && bounded(&c.run) && commit(&c.head)
            }
            Self::PullOpened { number: k } | Self::PullClosed { number: k } => number(k),
            Self::Merged { number: k, branch } => {
                number(k) && branch.as_deref().is_none_or(bounded)
            }
            Self::Opened(t) | Self::Closed(t) | Self::Reopened(t) => {
                number(&t.number) && t.milestone.as_deref().is_none_or(bounded)
            }
            Self::Labelled {
                number: k,
                label,
                milestone,
            } => number(k) && bounded(label) && milestone.as_deref().is_none_or(bounded),
        };
        if valid {
            Ok(())
        } else {
            Err(format!("invalid {} change fields", self.kind().name()))
        }
    }
}

/// A change on a project's committed stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub project: ProjectId,
    pub id: String,
    pub at_ms: u64,
    pub source: Source,
    #[serde(flatten)]
    pub detail: Detail,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    pub changes: Vec<Change>,
    pub next: Option<String>,
}

impl Page {
    pub fn from_changes(mut changes: Vec<Change>) -> Self {
        let next = (changes.len() > PAGE).then(|| changes[PAGE - 1].id.clone());
        changes.truncate(PAGE);
        Self { changes, next }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Delivery {
    pub id: String,
    pub detail: Detail,
}

/// The observed state of a single issue on an open list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub ticket: Ticket,
    pub labels: Option<BTreeSet<String>>,
    pub created_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum IssueStatus {
    Baseline,
    Open,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum Publication {
    Silent,
    Published,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
enum State {
    Baseline(u64),
    Issue {
        status: IssueStatus,
        labels: BTreeMap<String, Publication>,
    },
    Outcome(Kind, Publication),
    Head(String),
    Move,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Update {
    items: BTreeMap<String, State>,
    aliases: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) cleared: BTreeMap<crate::ids::MachineId, Option<u64>>,
}

/// A project's last observations and the delivery ids it has already received.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Feed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_change: Option<String>,
    serial: u64,
    items: BTreeMap<String, (u64, State)>,
    deliveries: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) disk: BTreeMap<crate::ids::MachineId, DiskState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DiskState {
    pub limit: Option<u64>,
    pub at_ms: u64,
}

impl Feed {
    pub(crate) fn apply(&mut self, update: &Update) {
        self.serial += 1;
        for (k, state) in &update.items {
            self.items.insert(k.clone(), (self.serial, state.clone()));
        }
        self.deliveries.extend(update.aliases.iter().cloned());
        for (m, barrier) in &update.cleared {
            if let Some(at_ms) = barrier {
                self.disk.insert(
                    m.clone(),
                    DiskState {
                        limit: None,
                        at_ms: *at_ms,
                    },
                );
            } else {
                self.disk.remove(m);
            }
        }
    }

    pub(crate) fn position(&self) -> u64 {
        self.serial
    }

    pub(crate) fn record(&mut self, change: &Change) {
        self.last_change = Some(change.id.clone());
        self.serial += 1;
        if let Detail::LowDisk {
            machine,
            disk_free_min,
            ..
        } = &change.detail
        {
            self.disk.insert(
                machine.clone(),
                DiskState {
                    limit: Some(*disk_free_min),
                    at_ms: change.at_ms,
                },
            );
        }
        if change.source == Source::Channel {
            self.deliveries.insert(change.id.clone());
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Issues,
    Code,
}

/// A source and the project observation sequence as a read began.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    source: String,
    serial: u64,
}

pub struct Sample<'a> {
    project: ProjectId,
    previous: Option<&'a Feed>,
    stamp: Stamp,
    updates: Update,
    public: Vec<Event>,
}

impl World {
    pub fn configured(&self, project: &ProjectId) -> Result<&crate::model::Project, String> {
        self.projects
            .get(project)
            .filter(|p| !p.leaving)
            .ok_or_else(|| format!("no configured project {project}"))
    }

    pub fn observation(&self, project: &ProjectId, part: Part) -> Option<Stamp> {
        let p = self.configured(project).ok()?;
        if !self.decides(&Stream::Project(project.clone())) {
            return None;
        }
        let (service, name) = match part {
            Part::Issues => (&p.tracker, &p.name),
            Part::Code => (&p.code_host, &p.repo),
        };
        Some(Stamp {
            source: format!("{part:?}/{service}/{name}/"),
            serial: self.repository_feeds.get(project).map_or(0, |f| f.serial),
        })
    }

    pub fn sample(
        &self,
        project: &ProjectId,
        part: Part,
        started: Option<&Stamp>,
    ) -> Option<Sample<'_>> {
        let mut stamp = self.observation(project, part)?;
        if let Some(started) = started {
            if started.source != stamp.source {
                return None;
            }
            stamp.serial = started.serial;
        }
        Some(Sample {
            project: project.clone(),
            previous: self.repository_feeds.get(project),
            stamp,
            updates: Update::default(),
            public: Vec::new(),
        })
    }

    pub fn delivered(&self, project: &ProjectId, id: &str) -> bool {
        self.repository_feeds
            .get(project)
            .is_some_and(|f| f.deliveries.contains(id))
    }

    pub(crate) fn emit(&self, project: &ProjectId, detail: &Detail) -> Result<Event, String> {
        self.configured(project)?;
        detail.validate()?;
        let serial = self
            .repository_feeds
            .get(project)
            .map_or(1, |f| f.serial + 1);
        Ok(change(
            project,
            detail.clone(),
            Source::Person,
            format!("person-{project}-{serial}"),
        ))
    }
}

fn change(project: &ProjectId, detail: Detail, source: Source, id: String) -> Event {
    Event::RepositoryChanged {
        change: Box::new(Change {
            project: project.clone(),
            id,
            at_ms: 0,
            source,
            detail,
        }),
    }
}

impl Sample<'_> {
    fn key(&self, name: &str, id: &str) -> String {
        format!("{}{name}/{id}", self.stamp.source)
    }

    fn state(&self, key: &str) -> Option<&State> {
        self.updates
            .items
            .get(key)
            .or_else(|| self.previous?.items.get(key).map(|(_, state)| state))
    }

    fn stale(&self, key: &str) -> bool {
        self.previous
            .and_then(|f| f.items.get(key))
            .is_some_and(|(serial, _)| *serial > self.stamp.serial)
    }

    fn remember(&mut self, key: String, state: State) -> bool {
        if self.state(&key) == Some(&state) || self.stale(&key) {
            return false;
        }
        self.updates.items.insert(key, state);
        true
    }

    fn publish(&mut self, detail: Detail, id: Option<&str>) {
        let (source, id) = match id {
            Some(id) => (Source::Channel, id.to_owned()),
            None => {
                let serial = self.previous.map_or(0, |f| f.serial);
                let token =
                    crate::version::token(&(&self.project, &self.stamp.source, serial, &detail));
                (Source::Read, format!("read-{token}"))
            }
        };
        self.public.push(change(&self.project, detail, source, id));
    }

    /// Compares one complete open list with its previous membership.
    pub fn listed(&mut self, now_ms: u64, issues: impl IntoIterator<Item = Listed>) {
        let baseline = self.key("sync", "");
        let since = match self.state(&baseline) {
            Some(State::Baseline(ms)) => Some(*ms),
            _ => None,
        };
        let mut seen = BTreeSet::new();
        for issue in issues {
            let ticket = issue.ticket;
            let key = self.key("issue", &ticket.number);
            seen.insert(key.clone());
            if self.stale(&key) || !number(&ticket.number) {
                continue;
            }
            let (status, mut labels) = match self.state(&key) {
                Some(State::Issue { status, labels }) => (Some(status.clone()), labels.clone()),
                _ => (None, BTreeMap::new()),
            };
            let next = match status {
                Some(IssueStatus::Closed) => {
                    self.publish(Detail::Reopened(ticket.clone()), None);
                    IssueStatus::Open
                }
                None if since
                    .zip(issue.created_ms)
                    .is_some_and(|(last, created)| created >= last) =>
                {
                    self.publish(Detail::Opened(ticket.clone()), None);
                    IssueStatus::Open
                }
                Some(IssueStatus::Open) => IssueStatus::Open,
                _ => IssueStatus::Baseline,
            };
            if let Some(listed) = issue.labels {
                labels.retain(|label, _| listed.contains(label));
                for label in listed.into_iter().filter(|label| bounded(label)) {
                    labels.entry(label).or_insert_with_key(|label| {
                        if status.is_none() {
                            return Publication::Silent;
                        }
                        self.publish(
                            Detail::Labelled {
                                number: ticket.number.clone(),
                                label: label.clone(),
                                milestone: ticket.milestone.clone(),
                            },
                            None,
                        );
                        Publication::Published
                    });
                }
            }
            self.remember(
                key,
                State::Issue {
                    status: next,
                    labels,
                },
            );
        }
        if since.is_none() {
            self.remember(baseline, State::Baseline(now_ms));
            return;
        }
        let prefix = self.key("issue", "");
        if let Some(feed) = self.previous {
            for (key, (_, state)) in feed
                .items
                .range(prefix.clone()..)
                .take_while(|(k, _)| k.starts_with(&prefix))
            {
                if seen.contains(key) {
                    continue;
                }
                if let State::Issue {
                    status: IssueStatus::Open | IssueStatus::Baseline,
                    labels,
                } = state
                    && self.remember(
                        key.clone(),
                        State::Issue {
                            status: IssueStatus::Closed,
                            labels: labels.clone(),
                        },
                    )
                {
                    let number = key[prefix.len()..].to_owned();
                    self.publish(
                        Detail::Closed(Ticket {
                            number,
                            milestone: None,
                        }),
                        None,
                    );
                }
            }
        }
    }

    pub fn finish(self) -> Vec<Event> {
        let mut events = self.public;
        if !self.updates.items.is_empty() || !self.updates.aliases.is_empty() {
            events.push(Event::RepositoryObserved {
                project: self.project,
                update: Box::new(self.updates),
            });
        }
        events
    }
}

/// One accepted issue delivery, including label removals that only update membership.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IssueNotice {
    Change(Delivery),
    Removed {
        id: String,
        number: String,
        label: String,
    },
}

impl Sample<'_> {
    pub fn fresh(&self, id: &str) -> bool {
        bounded(id)
            && !id.starts_with("read-")
            && !id.starts_with("person-")
            && !id.starts_with("disk-")
            && !self.previous.is_some_and(|f| f.deliveries.contains(id))
            && !self.updates.aliases.contains(id)
            && !self
                .public
                .iter()
                .any(|e| matches!(e,Event::RepositoryChanged{change} if change.id == id))
    }

    pub fn issue_notice(&mut self, notice: &IssueNotice) {
        match notice {
            IssueNotice::Change(delivery) => self.delivery(delivery),
            IssueNotice::Removed {
                id,
                number: key,
                label,
            } => {
                if !self.fresh(id) || !number(key) || !bounded(label) {
                    return;
                }
                let k = self.key("issue", key);
                if let Some(State::Issue { status, mut labels }) = self.state(&k).cloned()
                    && labels.remove(label).is_some()
                {
                    self.remember(k, State::Issue { status, labels });
                }
                self.updates.aliases.insert(id.clone());
            }
        }
    }

    fn move_key(&self, push: &Push) -> String {
        self.key(
            "move",
            &format!("{}/{}/{}", push.before, push.after, push.branch),
        )
    }

    pub fn knows_move(&self, push: &Push) -> bool {
        self.state(&self.move_key(push)).is_some()
    }

    pub fn head(&self, branch: &str) -> Option<&str> {
        match self.state(&self.key("branch", branch)) {
            Some(State::Head(head)) => Some(head),
            _ => None,
        }
    }

    fn moved(&mut self, push: &Push, delivered: bool) -> bool {
        let branch = self.key("branch", &push.branch);
        if !delivered && self.stale(&branch) {
            return false;
        }
        if !self.remember(self.move_key(push), State::Move) {
            return false;
        }
        if !delivered
            || self
                .head(&push.branch)
                .is_none_or(|head| head == push.before)
        {
            self.updates
                .items
                .insert(branch, State::Head(push.after.clone()));
        }
        true
    }

    pub fn delivery(&mut self, delivery: &Delivery) {
        let Delivery { id, detail } = delivery;
        if !self.fresh(id) || detail.validate().is_err() {
            return;
        }
        if !self.transition(detail, true) {
            self.updates.aliases.insert(id.clone());
            return;
        }
        self.publish(detail.clone(), Some(id));
    }

    pub fn code_read(&mut self, detail: Detail) {
        if detail.validate().is_ok() && self.transition(&detail, false) {
            self.publish(detail, None);
        }
    }

    /// A running check is evidence of a new run before its first terminal result.
    pub fn pending_check(&mut self, check: &Check) {
        let key = self.check_key(check);
        if self.state(&key).is_none()
            && commit(&check.head)
            && bounded(&check.run)
            && bounded(&check.branch)
        {
            self.remember(key, State::Baseline(0));
        }
    }

    fn check_key(&self, check: &Check) -> String {
        self.key(
            "check",
            &format!("{}/{}/{}", check.run, check.head, check.branch),
        )
    }

    fn transition(&mut self, detail: &Detail, delivered: bool) -> bool {
        let kind = detail.kind();
        let (key, state) = match detail {
            Detail::Opened(t) | Detail::Closed(t) | Detail::Reopened(t) => {
                let key = self.key("issue", &t.number);
                let labels = match self.state(&key) {
                    Some(State::Issue { labels, .. }) => labels.clone(),
                    _ => BTreeMap::new(),
                };
                let status = if kind == Kind::Closed {
                    IssueStatus::Closed
                } else {
                    IssueStatus::Open
                };
                (key, State::Issue { status, labels })
            }
            Detail::Labelled { number, label, .. } => {
                let key = self.key("issue", number);
                let (status, mut labels) = match self.state(&key).cloned() {
                    Some(State::Issue { status, labels }) => (status, labels),
                    _ => (IssueStatus::Baseline, BTreeMap::new()),
                };
                labels.insert(label.clone(), Publication::Published);
                (key, State::Issue { status, labels })
            }
            Detail::LowDisk { .. } => return false,
            Detail::Push(push) => return self.moved(push, delivered),
            Detail::CheckPassed(check) | Detail::CheckFailed(check) => {
                let key = self.check_key(check);
                let baseline = self.key("checks", &check.branch);
                let known = self.state(&key).is_some()
                    || self
                        .previous
                        .is_some_and(|f| f.items.contains_key(&baseline));
                self.remember(baseline, State::Baseline(0));
                return self.outcome(key, kind, delivered, known);
            }
            Detail::PullOpened { number }
            | Detail::Merged { number, .. }
            | Detail::PullClosed { number } => {
                let key = self.key("pull", number);
                let known = self.state(&key).is_some();
                return self.outcome(key, kind, delivered, known);
            }
        };
        self.remember(key, state)
    }

    fn outcome(&mut self, key: String, kind: Kind, delivered: bool, known: bool) -> bool {
        if let Some(State::Outcome(previous, publication)) = self.state(&key)
            && *previous == kind
        {
            if !delivered || *publication == Publication::Published {
                return false;
            }
            self.updates
                .items
                .insert(key, State::Outcome(kind, Publication::Published));
            return true;
        }
        let publish = delivered || known;
        let publication = if publish {
            Publication::Published
        } else {
            Publication::Silent
        };
        self.remember(key, State::Outcome(kind, publication)) && publish
    }
}

/// The kinds this service sees in the reads it already makes and in channel events.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Offers {
    pub reads: &'static [Kind],
    pub channel: &'static [Kind],
}

pub const ISSUES: &[Kind] = &[Kind::Opened, Kind::Closed, Kind::Reopened, Kind::Labelled];
pub const PULLS: &[Kind] = &[Kind::PullOpened, Kind::PullClosed, Kind::Merged];
pub const CODE: &[Kind] = &[
    Kind::Push,
    Kind::PullOpened,
    Kind::PullClosed,
    Kind::Merged,
    Kind::CheckPassed,
    Kind::CheckFailed,
];

impl Offers {
    pub fn check(self, source: Source, kind: Kind) -> Result<(), String> {
        let offered = match source {
            Source::Read => self.reads,
            Source::Channel => self.channel,
            Source::Person | Source::Machine => &[],
        };
        if offered.contains(&kind) {
            Ok(())
        } else {
            Err(format!("{} from {source:?}: not offered", kind.name()))
        }
    }
}
