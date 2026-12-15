//! Evidence for explicit cleanup, kept independently of released work slots.
use crate::ids::{AgentId, IssueId, MachineId, ProjectId};
use crate::model::{AgentState, FolderKind, Stage};
use crate::{Event, Stream, World};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;
use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, Ordering},
};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    branches: Vec<Branch>,
    terminals: Vec<Terminal>,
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

    pub(crate) fn ended(&mut self, a: &crate::model::Agent) {
        if let Some(t) = self.terminals.iter_mut().find(|t| {
            t.agent == a.id
                && t.started == a.started
                && a.secret_digest.as_ref().is_some_and(|d| d.0 == t.launch)
        }) {
            t.ended = true;
        }
    }

    pub(crate) fn reopen(&mut self) {
        self.branches.clear();
    }

    pub(crate) fn replace(&mut self, id: &ProjectId) {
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

pub(crate) struct Watch {
    pub permit: Permit,
    pub id: u64,
    pub project: Option<ProjectId>,
    pub issues: BTreeSet<IssueId>,
    pub names: BTreeSet<String>,
}

impl Request {
    pub(crate) fn watch(&self) -> Watch {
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

pub(crate) fn preview(event: &Event) -> bool {
    matches!(event, Event::Tidied { report } if report.dry_run)
}

pub(crate) fn failures(events: &[Event]) -> Option<String> {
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
    last: u64,
    pending: Option<Reservation>,
    retired: BTreeSet<Retire>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reservation {
    pub id: u64,
    pub project: Option<ProjectId>,
    targets: BTreeSet<Retire>,
}

impl Ledger {
    pub(crate) fn name_local(&mut self, n: &crate::naming::Naming<'_>) {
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

impl World {
    pub fn owns_branch(&self, issue: &IssueId, project: &ProjectId, name: &str) -> bool {
        self.issues.get(issue).is_some_and(|i| {
            i.tidy
                .branches
                .iter()
                .any(|b| &b.project == project && b.name == name && b.source.is_none())
        })
    }

    pub fn launch_proof(&self, agent: &AgentId) -> Option<&Terminal> {
        let a = self.agents.get(agent)?;
        let book = &self.issues.get(a.issue.as_ref()?)?.tidy;
        book.terminals.iter().find(|t| {
            t.agent == *agent
                && t.started == a.started
                && t.machine == a.machine
                && a.secret_digest.as_ref().is_some_and(|d| d.0 == t.launch)
        })
    }

    pub(crate) fn record_tidy(&mut self, issue: &IssueId, proof: &Proof) {
        let Some(i) = self.issues.get_mut(issue) else {
            return;
        };
        match proof {
            Proof::Created { project, branch } => {
                if branch.issue == *issue
                    && &branch.project == project
                    && branch.source.is_none()
                    && full_oid(&branch.origin)
                    && self
                        .projects
                        .get(project)
                        .is_some_and(|p| p.repo == branch.repo && p.code_host == branch.host)
                {
                    i.tidy.branches.retain(|b| {
                        b.project != *project
                            || b.machine != branch.machine
                            || b.checkout != branch.checkout
                    });
                    i.tidy.branches.push(*branch.clone());
                }
            }
            Proof::Merged(source) => {
                if i.stage == Stage::Merging
                    && full_oid(&source.head)
                    && i.pulls.get(&source.project) == Some(&source.number)
                    && !i.merged.contains(&source.project)
                    && !i.fork_pulls.contains(&source.project)
                {
                    for b in &mut i.tidy.branches {
                        if b.project == source.project
                            && b.name == source.branch
                            && b.host == source.host
                            && b.repo == source.repo
                            && b.source.is_none()
                        {
                            b.source = Some(source.clone());
                        }
                    }
                }
            }
            Proof::Opened(t) | Proof::Closed(t) => {
                if &t.issue == issue
                    && !t.terminal.is_empty()
                    && self.agents.get(&t.agent).is_some_and(|a| {
                        a.started == t.started
                            && t.group == a.group.0
                            && (!matches!(proof, Proof::Opened(_))
                                || (!t.closed && t.ended == (a.state == AgentState::Ended)))
                            && a.secret_digest.as_ref().is_some_and(|d| d.0 == t.launch)
                            && a.machine == t.machine
                            && a.issue.as_ref() == Some(issue)
                    })
                {
                    if matches!(proof, Proof::Opened(_)) {
                        i.tidy.terminals.retain(|prior| {
                            prior.agent != t.agent
                                && (prior.machine != t.machine
                                    || prior.runner != t.runner
                                    || prior.terminal != t.terminal)
                        });
                        i.tidy.terminals.push(t.clone());
                    } else if let Some(launch) =
                        i.tidy.terminals.iter_mut().find(|prior| *prior == t)
                    {
                        launch.closed = true;
                    }
                }
            }
        }
    }

    pub fn reservation(&self) -> Option<&Reservation> {
        self.tidy.get(&Stream::Global)?.pending.as_ref()
    }

    pub(crate) fn reserve_tidy(&mut self, reservation: &Reservation) {
        let state = self.tidy.entry(Stream::Global).or_default();
        if reservation.id <= state.last {
            return;
        }
        if let Some(lost) = state.pending.take() {
            state.retired.extend(lost.targets);
        }
        state.last = reservation.id;
        state.pending = Some(reservation.clone());
    }

    pub(crate) fn retire_tidy(&mut self, report: &Report) {
        if !report.dry_run {
            self.tidy
                .entry(stream(&report.project))
                .or_default()
                .retired
                .extend(report.retired.iter().cloned());
        }
    }

    pub(crate) fn finish_tidy(&mut self, request: u64) {
        if let Some(state) = self.tidy.get_mut(&Stream::Global)
            && state.last == request
        {
            state.pending = None;
        }
    }

    pub fn allow_tidy(&self, project: &Option<ProjectId>, dry_run: bool) -> Result<(), String> {
        if let Some(id) = project
            && self.projects.get(id).is_none_or(|p| p.leaving)
        {
            return Err(format!("unknown project {id}"));
        }
        if !self.decides(&stream(project)) || (!dry_run && !self.decides(&Stream::Global)) {
            return Err(format!(
                "{} belongs to another daemon",
                describe(project, dry_run)
            ));
        }
        Ok(())
    }

    fn protects(&self, branch: &Branch, source: &Source) -> Option<&'static str> {
        let repo = &source.project;
        if self
            .projects
            .get(repo)
            .is_none_or(|p| p.repo != source.repo || p.code_host != source.host)
            || branch.project != *repo
            || branch.name != source.branch
            || branch.host != source.host
            || branch.repo != source.repo
        {
            return Some("source repository changed");
        }
        if !self.issues.get(&branch.issue).is_some_and(|i| {
            i.stage == Stage::Done
                && i.has_merged
                && i.merged.contains(repo)
                && i.pulls.get(repo) == Some(&source.number)
                && i.branches.get(repo).is_none_or(|b| b == &branch.name)
        }) {
            return Some("issue has no matching completed merge");
        }
        let same = |id: &ProjectId| {
            self.projects
                .get(id)
                .is_some_and(|p| p.code_host == source.host && p.repo == source.repo)
        };
        if self.issues.values().any(|other| {
            other.stage != Stage::Done
                && other
                    .branches
                    .iter()
                    .any(|(id, name)| same(id) && name == &branch.name)
        }) {
            return Some("branch in use");
        }
        if self.folders.values().any(|f| {
            f.removing.as_ref().is_some_and(|r| {
                r.machine == branch.machine
                    && r.checkout == branch.checkout
                    && r.path == branch.path
            }) || f.holder.as_ref().is_some_and(|holder| {
                holder == &branch.issue
                    || self
                        .worktree_for(&f.id, holder)
                        .is_some_and(|(path, name)| {
                            (path == branch.path && f.machine == branch.machine)
                                || (name == branch.name && same(&f.project))
                        })
            })
        }) {
            return Some("worktree held or removal pending");
        }
        if self.agents.values().any(|a| {
            a.state != AgentState::Ended
                && (a.issue.as_ref() == Some(&branch.issue)
                    || a.issue.as_ref().is_some_and(|issue| {
                        a.held.iter().chain(a.folder.iter()).any(|f| {
                            self.worktree_for(f, issue).is_some_and(|(path, name)| {
                                (a.machine == branch.machine && path == branch.path)
                                    || (name == branch.name
                                        && self.folders.get(f).is_some_and(|f| same(&f.project)))
                            })
                        })
                    }))
        }) {
            return Some("active agent");
        }
        None
    }

    pub fn tidy_request(
        &self,
        project: &Option<ProjectId>,
        dry_run: bool,
    ) -> Result<Request, String> {
        self.select_tidy(project, dry_run, None)
    }

    pub fn select_tidy(
        &self,
        project: &Option<ProjectId>,
        dry_run: bool,
        continuing: Option<u64>,
    ) -> Result<Request, String> {
        self.allow_tidy(project, dry_run)?;
        let pending = self.reservation();
        if let Some(id) = continuing
            && !dry_run
            && pending.is_none_or(|r| r.id != id || &r.project != project)
        {
            return Err("tidy reservation changed, check the earlier run".into());
        }
        let retired = |target: &Retire| {
            self.tidy.values().any(|s| s.retired.contains(target))
                || pending.is_some_and(|r| Some(r.id) != continuing && r.targets.contains(target))
        };
        let id = self
            .tidy
            .get(&Stream::Global)
            .map_or(1, |s| s.last.saturating_add(1));
        let mut machines = BTreeMap::<MachineId, Machine>::new();
        for f in self.folders.values() {
            let p = &f.project;
            if f.leaving
                || !self.keeps(f)
                || project.as_ref().is_some_and(|id| id != p)
                || self.projects.get(p).is_none_or(|p| p.leaving)
                || !self.accepts(&f.machine, p)
            {
                continue;
            }
            let path = match &f.kind {
                FolderKind::Worktree { checkout } => checkout,
                FolderKind::Main | FolderKind::Clone => &f.path,
            };
            machines
                .entry(f.machine.clone())
                .or_default()
                .paths
                .entry(path.clone())
                .or_default()
                .insert(p.clone());
        }
        for i in self.issues.values() {
            for b in &i.tidy.branches {
                let Some(targets) = machines.get_mut(&b.machine) else {
                    continue;
                };
                if !targets
                    .paths
                    .get(&b.checkout)
                    .is_some_and(|ps| ps.contains(&b.project))
                {
                    continue;
                }
                let Some(source) = &b.source else { continue };
                let mut branch = b.clone();
                branch.local_done = retired(&b.local());
                branch.remote_done = retired(&Retire::Remote(source.clone()));
                if branch.local_done && branch.remote_done {
                    continue;
                }
                if let Some(why) = self.protects(b, source) {
                    targets.kept.push(Item {
                        target: format!("branch {} in {}", b.name, b.checkout),
                        action: Action::Keep(why.into()),
                    });
                } else {
                    targets.branches.push(branch);
                }
            }
            for t in &i.tidy.terminals {
                if let Some(targets) = machines.get_mut(&t.machine)
                    && targets.paths.values().any(|ps| {
                        ps.contains(&i.id.project)
                            || i.pulls.keys().any(|p| ps.contains(p))
                            || i.tidy
                                .branches
                                .iter()
                                .any(|b| b.machine == t.machine && ps.contains(&b.project))
                    })
                    && t.ended
                    && !retired(&Retire::Terminal(t.clone()))
                    && self.agents.get(&t.agent).is_none_or(|a| {
                        a.state == AgentState::Ended && self.launch_proof(&t.agent) == Some(t)
                    })
                    && !self.launch_pending(&t.agent)
                {
                    targets.terminals.push(t.clone());
                }
            }
        }
        Ok(Request {
            permit: Default::default(),
            id,
            project: project.clone(),
            dry_run,
            machines,
        })
    }
}
