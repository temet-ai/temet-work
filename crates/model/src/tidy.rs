//! Evidence for explicit cleanup, kept independently of released work slots.

use crate::ids::{AgentId, IssueId, MachineId, ProjectId};
use crate::{Event, Stream};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub branches: Vec<Branch>,
    pub terminals: Vec<Terminal>,
}

impl Book {
    pub fn is_empty(&self) -> bool {
        self.branches.is_empty() && self.terminals.is_empty()
    }

    pub(crate) fn name_local(&mut self, n: &crate::naming::Naming<'_>) {
        for b in &mut self.branches {
            n.id(&mut b.machine);
        }
        for t in &mut self.terminals {
            n.id(&mut t.machine);
        }
    }

    pub fn ended(&mut self, a: &crate::model::Agent) {
        if let Some(t) = self.terminals.iter_mut().find(|t| {
            t.agent == a.id
                && t.started == a.started
                && a.secret_digest.as_ref().is_some_and(|d| d.0 == t.launch)
        }) {
            t.ended = true;
        }
    }

    pub fn reopen(&mut self) {
        self.branches.clear();
    }

    pub fn replace(&mut self, id: &ProjectId) {
        self.branches.retain(|b| &b.project != id);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Source {
    pub project: ProjectId,
    pub host: String,
    pub repo: String,
    pub number: String,
    pub branch: String,
    pub head: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub project: ProjectId,
    pub host: String,
    pub repo: String,
    pub issue: IssueId,
    pub run: u64,
    pub machine: MachineId,
    pub checkout: String,
    pub origin: String,
    pub path: String,
    pub name: String,
    pub source: Option<Source>,
    pub local_done: bool,
    pub remote_done: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Terminal {
    #[serde(default)]
    pub core: Option<String>,
    pub launch: String,
    pub group: String,
    pub issue: IssueId,
    pub agent: AgentId,
    pub started: u64,
    pub runner: String,
    pub machine: MachineId,
    pub terminal: String,
    pub closed: bool,
    pub ended: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Proof {
    Created {
        project: ProjectId,
        branch: Box<Branch>,
    },
    Merged(Source),
    Opened(Terminal),
    Closed(Terminal),
}

pub fn proof(issue: &IssueId, proof: Proof) -> Event {
    Event::TidyProof {
        issue: issue.clone(),
        proof: Box::new(proof),
    }
}

pub fn full_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes().all(|b| b.is_ascii_hexdigit())
        && s.bytes().any(|b| b != b'0')
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Retire {
    Local {
        project: ProjectId,
        issue: IssueId,
        machine: MachineId,
        checkout: String,
        run: u64,
    },
    Remote(Source),
    Terminal(Terminal),
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    Remove,
    Absent,
    Automatic,
    Keep(String),
    Failed(String),
}

impl Action {
    pub fn finished(&self) -> bool {
        matches!(self, Self::Remove | Self::Absent | Self::Automatic)
    }

    pub fn line(&self, dry_run: bool) -> String {
        match self {
            Self::Remove if dry_run => "would remove".into(),
            Self::Remove => "removed".into(),
            Self::Absent => "already absent".into(),
            Self::Automatic => "host removes branches on merge".into(),
            Self::Keep(why) => format!("kept ({why})"),
            Self::Failed(why) => format!("failed ({why})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Item {
    pub target: String,
    pub action: Action,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub request: u64,
    pub project: Option<ProjectId>,
    pub dry_run: bool,
    pub machine: MachineId,
    pub items: Vec<Item>,
    pub retired: Vec<Retire>,
}

impl Report {
    pub fn item(&mut self, target: String, action: Action) {
        self.items.push(Item { target, action });
    }

    pub fn event(mut self) -> Event {
        self.items.sort();
        Event::Tidied {
            report: Box::new(self),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub paths: BTreeMap<String, BTreeSet<ProjectId>>,
    pub branches: Vec<Branch>,
    pub terminals: Vec<Terminal>,
    pub kept: Vec<Item>,
}

#[derive(Clone, Debug)]
pub struct Request {
    pub permit: Permit,
    pub id: u64,
    pub project: Option<ProjectId>,
    pub dry_run: bool,
    pub machines: BTreeMap<MachineId, Machine>,
}

impl Request {
    pub fn report(&self, machine: &MachineId) -> Report {
        Report {
            request: self.id,
            project: self.project.clone(),
            dry_run: self.dry_run,
            machine: machine.clone(),
            items: self.machines[machine].kept.clone(),
            retired: Vec::new(),
        }
    }

    /// One operation per remote, even if more than one machine saw it.
    pub fn sources(&self) -> BTreeMap<Source, bool> {
        let mut sources = BTreeMap::new();
        for branch in self.machines.values().flat_map(|m| &m.branches) {
            if let Some(source) = &branch.source {
                let retired = sources.entry(source.clone()).or_insert(false);
                *retired |= branch.remote_done;
            }
        }
        sources
    }
}

#[derive(Clone, Debug, Default)]
pub struct Permit(Arc<AtomicBool>);

impl Permit {
    pub fn valid(&self) -> bool {
        !self.0.load(Ordering::Acquire)
    }

    pub fn revoke(&self) {
        self.0.store(true, Ordering::Release);
    }
}

pub struct Watch {
    pub permit: Permit,
    pub id: u64,
    pub project: Option<ProjectId>,
    pub issues: BTreeSet<IssueId>,
    pub names: BTreeSet<String>,
}

impl Request {
    pub fn watch(&self) -> Watch {
        let branches = self.machines.values().flat_map(|m| &m.branches);
        Watch {
            id: self.id,
            project: self.project.clone(),
            permit: self.permit.clone(),
            issues: branches.clone().map(|b| b.issue.clone()).collect(),
            names: branches.map(|b| b.name.clone()).collect(),
        }
    }

    pub fn recheck(&self, current: &Request) {
        if self.machines.iter().any(|(id, m)| {
            m.branches.iter().any(|b| {
                !current
                    .machines
                    .get(id)
                    .is_some_and(|now| now.branches.contains(b))
            })
        }) {
            self.permit.revoke();
        }
    }
}

#[derive(Clone)]
pub struct Write(Arc<dyn Fn(&Permit) -> Action + Send + Sync>);

impl Write {
    pub fn once(write: impl Fn(&Permit) -> Action + Send + Sync + 'static) -> Self {
        let result = OnceLock::new();
        Self(Arc::new(move |permit| {
            result.get_or_init(|| write(permit)).clone()
        }))
    }
}

impl std::fmt::Debug for Write {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("pending branch deletion")
    }
}

#[derive(Clone, Debug)]
pub struct Checked {
    pub action: Action,
    pub local_safe: bool,
    pub write: Option<Write>,
}

impl Checked {
    pub fn apply(&mut self, permit: &Permit) {
        if let Some(write) = self.write.take() {
            self.action = if permit.valid() {
                (write.0)(permit)
            } else {
                Action::Keep("ownership changed".into())
            };
            self.local_safe = self.action == Action::Remove;
        }
    }
}

pub type Answers = BTreeMap<Source, Checked>;
pub type Checks = Pin<Box<dyn Future<Output = Answers> + Send>>;

pub fn stream(project: &Option<ProjectId>) -> Stream {
    project.clone().map_or(Stream::Global, Stream::Project)
}

pub fn describe(project: &Option<ProjectId>, dry_run: bool) -> String {
    let scope = project.as_ref().map_or("all projects", |p| &p.0);
    let what = if dry_run { "preview tidy" } else { "tidy" };
    format!("{what} {scope}")
}

pub fn preview(event: &Event) -> bool {
    matches!(event, Event::Tidied { report } if report.dry_run)
}

pub fn failures(events: &[Event]) -> Option<String> {
    events
        .iter()
        .any(|e| {
            matches!(e, Event::Tidied { report }
                if !report.dry_run && report.items.iter().any(|i| matches!(i.action, Action::Failed(_))))
        })
        .then(|| render(events))
}

pub fn render(events: &[Event]) -> String {
    let mut lines = Vec::new();
    for event in events {
        if let Event::Tidied { report } = event {
            let machine = &report.machine;
            if report.items.is_empty() {
                lines.push(format!("{machine}: nothing to clean"));
            }
            for item in &report.items {
                lines.push(format!(
                    "{machine}: {}: {}",
                    item.target,
                    item.action.line(report.dry_run)
                ));
            }
        }
    }
    if lines.is_empty() {
        "No configured checkouts to clean".into()
    } else {
        lines.join("\n")
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub last: u64,
    pub pending: Option<Reservation>,
    pub retired: BTreeSet<Retire>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub id: u64,
    pub project: Option<ProjectId>,
    pub targets: BTreeSet<Retire>,
}

impl Ledger {
    pub fn name_local(&mut self, n: &crate::naming::Naming<'_>) {
        let name = |targets: &mut BTreeSet<Retire>| {
            *targets = std::mem::take(targets)
                .into_iter()
                .map(|mut t| {
                    match &mut t {
                        Retire::Local { machine, .. } => n.id(machine),
                        Retire::Terminal(t) => n.id(&mut t.machine),
                        Retire::Remote(_) => {}
                    }
                    t
                })
                .collect();
        };
        name(&mut self.retired);
        if let Some(r) = &mut self.pending {
            name(&mut r.targets);
        }
    }
}

impl Branch {
    pub fn local(&self) -> Retire {
        Retire::Local {
            project: self.project.clone(),
            issue: self.issue.clone(),
            machine: self.machine.clone(),
            checkout: self.checkout.clone(),
            run: self.run,
        }
    }
}

impl Machine {
    pub fn targets(&self) -> impl Iterator<Item = Retire> + '_ {
        self.branches
            .iter()
            .flat_map(|b| std::iter::once(b.local()).chain(b.source.clone().map(Retire::Remote)))
            .chain(self.terminals.iter().cloned().map(Retire::Terminal))
    }
}

impl Request {
    pub fn reservation(&self) -> Event {
        Event::TidyStarted {
            reservation: Box::new(Reservation {
                id: self.id,
                project: self.project.clone(),
                targets: self.machines.values().flat_map(Machine::targets).collect(),
            }),
        }
    }
}
