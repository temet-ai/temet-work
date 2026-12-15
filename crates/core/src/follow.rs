//! The state as keyed items for a front end that follows a summary: a line per project and no
//! issue. A followed project adds its issues without their heavy fields, and a followed issue
//! adds those. [`Snapshot::diff`] names what changed; [`Following`] says which items are heard.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::ids::{AgentId, GroupId, IssueId, MilestoneId, ProjectId};
use crate::model::Cost;
use crate::view::{
    Agent, Check, Decision, Group, Issue, MessageLine, Milestone, NoteLine, OutcomeCount,
    PersonCheck, Project, Review, StageRow, StageWord, StateWord, StatusWord, View,
};

/// What a connection follows besides the summary.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Followed {
    /// Every open issue of one project, without their heavy fields.
    Project(ProjectId),
    /// One issue's heavy fields.
    Issue(IssueId),
    /// The open tracker rows of one project, with pending edits.
    List(ProjectId),
}

/// Where an item sits in a [`Snapshot`].
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Key {
    /// The daemon's own line.
    Daemon,
    /// What is wrong now.
    Problems,
    /// What the machine file lists.
    Machine,
    Machines,
    Accounts,
    Tracker(ProjectId),
    /// One project's summary.
    Project(ProjectId),
    /// One group.
    Group(GroupId),
    /// One agent.
    Agent(AgentId),
    /// One open issue, as `project#key`, without its heavy fields.
    Issue(String),
    /// One open issue's heavy fields, as `project#key`.
    Detail(String),
    /// A row in one project's open listing.
    List(ProjectId, crate::list::RowId),
    /// A notice that lasts, by its id.
    Notice(String),
}

/// What the daemon says of itself: whether a person holds it, the time of its last timed event,
/// how many issues are done and what came of the reviews and rulings.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DaemonLine {
    /// Whether a person has held the daemon.
    pub held: bool,
    /// When the hold began, in milliseconds since 1970.
    pub held_since: Option<u64>,
    /// The time of the last timed event the daemon applied, in milliseconds since 1970.
    pub as_of_ms: Option<u64>,
    /// The name the daemon's own machine has ([`View::own_machine`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_machine: Option<crate::ids::MachineId>,
    /// How many issues are done, over every project.
    pub done: usize,
    /// How many verdicts and rulings came to each outcome.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<OutcomeCount>,
}

/// How many of a project's open issues are at one stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageCount {
    /// The stage.
    pub stage: StageWord,
    /// How many issues.
    pub issues: usize,
}

/// An open issue with an agent on it, or one a person stopped.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtWork {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// The revision of the issue shown here.
    #[serde(default)]
    pub version: u64,
    /// `project#key`.
    pub id: String,
    /// Its title.
    pub title: String,
    /// The project's stage name.
    pub stage: String,
    /// Its board column in the project flow.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// Its current status.
    #[serde(default)]
    pub status: StatusWord,
    /// The loop state within the stage.
    #[serde(default)]
    pub loop_word: StageWord,
    /// The milestone it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<MilestoneId>,
    /// The agents on it that have not ended.
    pub agents: Vec<AgentId>,
    /// The agent a person stopped on it, while nothing starts on it until a person starts it again.
    pub stopped: Option<AgentId>,
}

/// One project, without any of its issues.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSummary {
    /// The project, with its done count.
    pub project: Project,
    /// How many open issues are at each stage, the stages with none left out.
    pub stages: Vec<StageCount>,
    /// Its milestones, with done and total.
    pub milestones: Vec<Milestone>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<crate::view::WriteLine>,
    /// Its issues with an agent on them or stopped.
    pub at_work: Vec<AtWork>,
    /// The decisions that wait on a person: costly to undo, not overturned, not past their point.
    pub waiting: Vec<Decision>,
}

/// A command transition, correlated with the sender's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandProgress {
    pub id: String,
    #[serde(flatten)]
    pub state: CommandState,
}

/// The progress all followers may see. Refusal details contain no command arguments.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CommandState {
    Pending,
    Done,
    Refused {
        why: String,
        #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
        conflict: Option<crate::reply::Conflict>,
    },
}

impl CommandProgress {
    /// Begins a command.
    pub fn pending(id: String) -> Self {
        Self {
            id,
            state: CommandState::Pending,
        }
    }

    /// Closes a command after its result is committed.
    pub fn finished(id: String, reply: &crate::Reply) -> Option<Self> {
        let state = match reply {
            crate::Reply::Refused { conflict, .. } => CommandState::Refused {
                why: if conflict.is_some() {
                    "the record changed since it was read"
                } else {
                    "the command was refused"
                }
                .into(),
                conflict: conflict.clone(),
            },
            crate::Reply::Write {
                progress: crate::write::Progress::Pending,
                ..
            } => return None,
            _ => CommandState::Done,
        };
        Some(Self { id, state })
    }

    /// Closes a command whose batch could not be committed.
    pub fn discarded(id: String) -> Self {
        Self::refused(id, "the store did not keep the command")
    }

    /// Closes a mirror write at the service result.
    pub fn mirror(event: &crate::Event) -> Option<Self> {
        match event {
            crate::Event::WriteDone { id, .. } => Some(Self {
                id: id.clone(),
                state: CommandState::Done,
            }),
            crate::Event::WriteFailed { id, .. } => Some(Self::refused(
                id.clone(),
                "the repository service failed the write",
            )),
            _ => None,
        }
    }

    fn refused(id: String, why: &str) -> Self {
        Self {
            id,
            state: CommandState::Refused {
                why: why.into(),
                conflict: None,
            },
        }
    }
}

/// An open issue as a followed project sends it: the view's issue with its notes, messages,
/// reviews, checks, dependency chain, person checks and use left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct IssueLine {
    /// The issue, those fields empty.
    pub issue: Issue,
    /// How many of its decisions are not overturned.
    pub decisions: usize,
    /// How many of its decisions a person can still overturn.
    pub open: usize,
}

/// What a followed issue adds to its line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct IssueDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<crate::summary::Summary>,
    /// The revision of the issue shown here.
    #[serde(default)]
    pub version: u64,
    /// Its open dependencies and their stages, nearest first.
    #[serde(default)]
    pub dependency_chain: Vec<crate::view::Dependency>,
    /// Session requests, completed review rounds and allocated worktree space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_health: Option<crate::work_health::WorkHealth>,
    /// The effective settings for its stage roles.
    #[serde(default)]
    pub choices: Vec<crate::role_choice::RoleChoice>,
    /// The runtimes this build offers.
    #[serde(default)]
    pub offers: Vec<crate::role_choice::Offer>,
    /// `project#key`.
    pub id: String,
    /// Its stage rows in flow order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<StageRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editor: Option<crate::workflow::EditableWorkflow>,
    /// Its notes, oldest first.
    pub notes: Vec<NoteLine>,
    /// The issue's latest twenty steps, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::model::IssueStep>,
    /// Its messages, oldest first.
    pub messages: Vec<MessageLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peer_questions: Vec<crate::view::PeerQuestionLine>,
    /// Its review rounds.
    pub reviews: Vec<Review>,
    /// Its plan's checks.
    pub checks: Vec<Check>,
    /// The checks a person holds it to.
    pub person_checks: Vec<PersonCheck>,
    /// What its ended agents used.
    pub used: Vec<crate::used::RoleUse>,
    /// Its decisions, by number.
    pub decisions: Vec<Decision>,
}

/// The value at a [`Key`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Item {
    /// At [`Key::Daemon`].
    Daemon(DaemonLine),
    /// At [`Key::Problems`], by where each came from.
    Problems(BTreeMap<String, String>),
    /// At [`Key::Machine`].
    Machine(Box<crate::machine::MachineView>),
    Machines(Vec<crate::view::MachineLine>),
    Accounts(Vec<crate::view::AccountLine>),
    Tracker(ProjectId, crate::view::TrackerState),
    /// At [`Key::Project`].
    Project(Box<ProjectSummary>),
    /// At [`Key::Group`].
    Group(Group),
    /// At [`Key::Agent`].
    Agent(Box<Agent>),
    /// At [`Key::Issue`].
    Issue(Box<IssueLine>),
    /// At [`Key::Detail`].
    Detail(Box<IssueDetail>),
    /// A projected tracker row, without the write command or its arguments.
    List(Box<crate::list::Entry>),
    /// At [`Key::Notice`].
    Notice(crate::notice::Record),
}

impl Item {
    /// Where the item sits.
    pub fn key(&self) -> Key {
        match self {
            Self::Daemon(_) => Key::Daemon,
            Self::Problems(_) => Key::Problems,
            Self::Machine(_) => Key::Machine,
            Self::Machines(_) => Key::Machines,
            Self::Accounts(_) => Key::Accounts,
            Self::Tracker(id, _) => Key::Tracker(id.clone()),
            Self::Project(p) => Key::Project(p.project.id.clone()),
            Self::Group(g) => Key::Group(g.id.clone()),
            Self::Agent(a) => Key::Agent(a.id.clone()),
            Self::Issue(l) => Key::Issue(l.issue.id.clone()),
            Self::Detail(d) => Key::Detail(d.id.clone()),
            Self::List(row) => Key::List(row.project.clone(), row.id.clone()),
            Self::Notice(record) => Key::Notice(record.id.clone()),
        }
    }
}

/// One change to a follower's items: an item's new value, or an item that is gone.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// The item's new value, whether or not it was there before.
    Put(Item),
    /// The item no longer exists, or is no longer followed.
    Gone(Key),
}

impl Change {
    /// The key it names.
    pub fn key(&self) -> Key {
        match self {
            Self::Put(item) => item.key(),
            Self::Gone(key) => key.clone(),
        }
    }
}

/// The project an issue id (`project#key`) names.
fn project_of(issue: &str) -> &str {
    issue.rsplit_once('#').map_or(issue, |(project, _)| project)
}

/// The items of one state of the daemon, by key. A client holds the same type: it applies each
/// [`Change`] it is sent ([`Snapshot::apply`]) and reads the state back ([`Snapshot::view`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    /// Which build of the daemon's state this is; larger for a later one. Not part of the items.
    pub version: u64,
    /// The items.
    pub items: BTreeMap<Key, Item>,
}

/// What a client holds: the items it has been sent.
pub type Mirror = Snapshot;

impl Snapshot {
    /// Adds open stage editors and closed stage rows to subscription details.
    pub fn for_followers(view: &View, world: &crate::World, version: u64) -> Self {
        let _graphs = crate::milestone_run::GraphPass::begin();
        let _memo = crate::memo::ReadPass::begin(world);
        let mut pass = crate::workflow::Pass::default();
        let mut snapshot = Self::of(view, version);
        let mut projects = BTreeMap::new();
        for item in snapshot.items.values_mut() {
            if let Item::Detail(detail) = item
                && let Some(id) = IssueId::parse(&detail.id)
                && world.issues.contains_key(&id)
            {
                let flow = projects
                    .entry(id.project.clone())
                    .or_insert_with(|| world.project_flow(&id.project));
                detail.editor = world.editable_workflow(&id, flow);
            }
        }
        let mut agents = BTreeMap::new();
        for agent in world.agents.values() {
            if let Some(id) = &agent.issue {
                agents.entry(id).or_insert_with(Vec::new).push(agent);
            }
        }
        for issue in world
            .issues
            .values()
            .filter(|i| i.stage == crate::model::Stage::Done)
        {
            let project = projects
                .entry(issue.id.project.clone())
                .or_insert_with(|| world.project_flow(&issue.id.project));
            let flow = world.flow_for_view(issue, project, &mut pass);
            let item = Item::Detail(Box::new(IssueDetail {
                id: issue.id.to_string(),
                version: world.updated.revision(&issue.id),
                stages: crate::view::stage_rows(
                    world,
                    issue,
                    flow,
                    flow.place(issue).as_ref(),
                    agents.get(&issue.id).map_or(&[], Vec::as_slice),
                    &[],
                ),
                ..Default::default()
            }));
            snapshot.items.insert(item.key(), item);
        }
        snapshot
    }

    /// The items of `view`: everything the daemon knows, issues and their heavy fields included.
    pub fn of(view: &View, version: u64) -> Self {
        let mut items = BTreeMap::new();
        let mut put = |item: Item| {
            items.insert(item.key(), item);
        };
        put(Item::Daemon(DaemonLine {
            held: view.held,
            held_since: view.held_since,
            as_of_ms: view.as_of_ms,
            own_machine: view.own_machine.clone(),
            done: view.done,
            outcomes: view.judged.outcomes.clone(),
        }));
        put(Item::Problems(view.problems.clone()));
        put(Item::Machine(view.machine.clone()));
        put(Item::Machines(view.machines.clone()));
        put(Item::Accounts(view.accounts.clone()));
        for project in &view.projects {
            if let Some(state) = &project.tracker {
                put(Item::Tracker(project.id.clone(), state.clone()));
            }
            put(Item::Project(Box::new(summary(view, project))));
        }
        for group in &view.groups {
            put(Item::Group(group.clone()));
        }
        for agent in &view.agents {
            put(Item::Agent(Box::new(agent.clone())));
        }
        for issue in &view.issues {
            let own: Vec<&Decision> = view
                .decisions
                .iter()
                .filter(|d| d.issue == issue.id)
                .collect();
            put(Item::Detail(Box::new(IssueDetail {
                summary: issue.summary_detail.clone(),
                version: issue.version,
                dependency_chain: issue.dependency_chain.clone(),
                id: issue.id.clone(),
                stages: issue.stages.clone(),
                editor: issue.editor.clone(),
                choices: issue.choices.clone(),
                offers: issue.offers.clone(),
                notes: issue.notes.clone(),
                steps: issue.steps.clone(),
                messages: issue.messages.clone(),
                peer_questions: issue.peer_questions.clone(),
                work_health: issue.work_health.clone(),
                reviews: issue.reviews.clone(),
                checks: issue.checks.clone(),
                person_checks: issue.person_checks.clone(),
                used: issue.used.clone(),
                decisions: own.iter().map(|d| (*d).clone()).collect(),
            })));
            put(Item::Issue(Box::new(IssueLine {
                decisions: own.iter().filter(|d| d.overturned_to.is_none()).count(),
                open: own.iter().filter(|d| open(d)).count(),
                issue: Issue {
                    summary_detail: None,
                    stages: Vec::new(),
                    editor: None,
                    dependency_chain: Vec::new(),
                    choices: Vec::new(),
                    offers: Vec::new(),
                    notes: Vec::new(),
                    steps: Vec::new(),
                    messages: Vec::new(),
                    peer_questions: Vec::new(),
                    work_health: None,
                    reviews: Vec::new(),
                    checks: Vec::new(),
                    person_checks: Vec::new(),
                    used: Vec::new(),
                    ..issue.clone()
                },
            })));
        }
        Self { version, items }
    }

    /// What `other` has that this does not or has otherwise, then what this has that `other` has
    /// not, each in key order: the changes that turn this into `other`.
    pub fn diff(&self, other: &Self) -> Vec<Change> {
        self.changes(other, |_| true)
    }

    /// Differences for the ordinary view, whose snapshots omit the lists and notices that
    /// are sent as they are committed.
    pub fn summary_diff(&self, other: &Self) -> Vec<Change> {
        self.changes(other, |key| !matches!(key, Key::List(..) | Key::Notice(_)))
    }

    fn changes(&self, other: &Self, include: impl Fn(&Key) -> bool) -> Vec<Change> {
        let mut changes: Vec<Change> = other
            .items
            .iter()
            .filter(|(key, item)| include(key) && self.items.get(*key) != Some(*item))
            .map(|(_, item)| Change::Put(item.clone()))
            .collect();
        changes.extend(
            self.items
                .keys()
                .filter(|key| include(key) && !other.items.contains_key(*key))
                .map(|key| Change::Gone(key.clone())),
        );
        changes
    }

    /// Every item as a [`Change::Put`], in key order.
    pub fn puts(&self) -> Vec<Change> {
        self.items.values().cloned().map(Change::Put).collect()
    }

    /// Takes in `changes`, and says which keys they changed, in order: a put of what is held
    /// already, or the removal of what is not, changes nothing.
    pub fn apply(&mut self, changes: &[Change]) -> Vec<Key> {
        changes
            .iter()
            .filter_map(|change| {
                let key = change.key();
                let changed = match change {
                    Change::Put(item) => {
                        let held = self.items.get(&key) == Some(item);
                        if !held {
                            self.items.insert(key.clone(), item.clone());
                        }
                        !held
                    }
                    Change::Gone(_) => self.items.remove(&key).is_some(),
                };
                changed.then_some(key)
            })
            .collect()
    }

    /// The items `following` hears.
    pub fn heard_by(&self, following: &Following) -> Self {
        Self {
            version: self.version,
            items: self
                .items
                .iter()
                .filter(|(key, _)| following.hears(key))
                .map(|(key, item)| (key.clone(), item.clone()))
                .collect(),
        }
    }

    /// The projected rows held for one project, in key order.
    pub fn list<'a>(
        &'a self,
        project: &'a ProjectId,
    ) -> impl Iterator<Item = &'a crate::list::Entry> {
        self.items.values().filter_map(move |item| match item {
            Item::List(row) if &row.project == project => Some(row.as_ref()),
            _ => None,
        })
    }

    /// The notices held, by id.
    pub fn notices(&self) -> impl Iterator<Item = &crate::notice::Record> {
        self.items.values().filter_map(|item| match item {
            Item::Notice(record) => Some(record),
            _ => None,
        })
    }

    /// The state as a [`View`], from what is held. A project whose issues are held lists them,
    /// with the heavy fields of those whose detail is held; any other lists only its issues at
    /// work, as the summary names them, and no decision but those that wait on a person.
    pub fn view(&self) -> View {
        let mut view = View {
            machines: Vec::new(),
            accounts: Vec::new(),
            projects: Vec::new(),
            milestones: Vec::new(),
            writes: Vec::new(),
            groups: Vec::new(),
            issues: Vec::new(),
            done: 0,
            agents: Vec::new(),
            decisions: Vec::new(),
            problems: BTreeMap::new(),
            held: false,
            held_since: None,
            as_of_ms: None,
            own_machine: None,
            judged: Box::default(),
            machine: Box::default(),
        };
        let mut decisions: BTreeMap<u64, Decision> = BTreeMap::new();
        let loaded: BTreeSet<&str> = self
            .items
            .keys()
            .filter_map(|key| match key {
                Key::Issue(id) => Some(project_of(id)),
                _ => None,
            })
            .collect();
        for item in self.items.values() {
            match item {
                Item::Daemon(d) => {
                    view.held = d.held;
                    view.held_since = d.held_since;
                    view.as_of_ms = d.as_of_ms;
                    view.own_machine.clone_from(&d.own_machine);
                    view.done = d.done;
                    view.judged.outcomes = d.outcomes.clone();
                }
                Item::Problems(problems) => view.problems = problems.clone(),
                Item::Machines(lines) => view.machines = lines.clone(),
                Item::Accounts(lines) => view.accounts = lines.clone(),
                Item::Tracker(..) => {}
                Item::Machine(machine) => view.machine = machine.clone(),
                Item::Project(p) => {
                    let mut project = p.project.clone();
                    if let Some(Item::Tracker(_, state)) =
                        self.items.get(&Key::Tracker(project.id.clone()))
                    {
                        project.tracker = Some(state.clone());
                    }
                    view.projects.push(project);
                    view.writes.extend(p.writes.iter().cloned());
                    view.milestones.extend(p.milestones.iter().cloned());
                    for d in &p.waiting {
                        decisions.insert(d.id, d.clone());
                    }
                    if !loaded.contains(p.project.id.0.as_str()) {
                        view.issues.extend(p.at_work.iter().map(thin));
                    }
                }
                Item::Group(g) => view.groups.push(g.clone()),
                Item::Agent(a) => view.agents.push((**a).clone()),
                Item::List(_) | Item::Notice(_) => {}
                Item::Issue(line) => {
                    let mut issue = line.issue.clone();
                    if let Some(Item::Detail(d)) = self.items.get(&Key::Detail(issue.id.clone())) {
                        issue.summary_detail = d.summary.clone();
                        issue.stages = d.stages.clone();
                        issue.editor = d.editor.clone();
                        issue.dependency_chain = d.dependency_chain.clone();
                        issue.notes = d.notes.clone();
                        issue.steps = d.steps.clone();
                        issue.messages = d.messages.clone();
                        issue.peer_questions = d.peer_questions.clone();
                        issue.work_health = d.work_health.clone();
                        issue.reviews = d.reviews.clone();
                        issue.checks = d.checks.clone();
                        issue.person_checks = d.person_checks.clone();
                        issue.used = d.used.clone();
                        issue.choices = d.choices.clone();
                        issue.offers = d.offers.clone();
                    }
                    view.issues.push(issue);
                }
                Item::Detail(d) => {
                    for decision in &d.decisions {
                        decisions.insert(decision.id, decision.clone());
                    }
                }
            }
        }
        view.decisions = decisions.into_values().collect();
        view
    }

    /// How many decisions of each issue a held issue line counts: those not overturned, and
    /// those a person can still overturn.
    pub fn decision_counts(&self) -> BTreeMap<String, (usize, usize)> {
        self.items
            .values()
            .filter_map(|item| match item {
                Item::Issue(l) => Some((l.issue.id.clone(), (l.decisions, l.open))),
                _ => None,
            })
            .collect()
    }
}

/// Whether a person can still overturn `d`: it is not overturned and its point has not passed.
fn open(d: &Decision) -> bool {
    d.overturned_to.is_none() && d.point.as_ref().is_none_or(|p| !p.passed)
}

/// An issue as the summary names it at work: only what it holds.
fn thin(at: &AtWork) -> Issue {
    Issue {
        summary: at.summary.clone(),
        summary_detail: None,
        version: at.version,
        choices: Vec::new(),
        offers: Vec::new(),
        id: at.id.clone(),
        title: at.title.clone(),
        stage: at.stage.clone(),
        column: at.column.clone(),
        status: at.status,
        close_kind: None,
        stages: Vec::new(),
        editor: None,
        loop_word: at.loop_word,
        stage_text: String::new(),
        milestone: at.milestone.clone(),
        group: None,
        depends_on: Vec::new(),
        round: 0,
        pulls: Vec::new(),
        review_ok: false,
        checks_ok: None,
        agents: at.agents.clone(),
        updated_ms: None,
        checks: Vec::new(),
        person_checks: Vec::new(),
        work_health: None,
        reviews: Vec::new(),
        moves: Vec::new(),
        move_lanes: Vec::new(),
        skipped: Default::default(),
        stopped: at.stopped.clone(),
        stopped_since: None,
        assignable: Vec::new(),
        waits: Vec::new(),
        workflow_stop: None,
        workflow_stop_state: crate::view::StopState::None,
        open_blockers: Vec::new(),
        dependency_chain: Vec::new(),
        notes: Vec::new(),
        steps: Vec::new(),
        used: Vec::new(),
        messages: Vec::new(),
        peer_questions: Vec::new(),
    }
}

/// `project`'s summary in `view`.
fn summary(view: &View, project: &Project) -> ProjectSummary {
    let own: Vec<&Issue> = view
        .issues
        .iter()
        .filter(|i| project_of(&i.id) == project.id.0)
        .collect();
    let stages = StageWord::ALL
        .into_iter()
        .filter_map(|stage| {
            let issues = own.iter().filter(|i| i.loop_word() == stage).count();
            (issues > 0).then_some(StageCount { stage, issues })
        })
        .collect();
    let at_work = own
        .iter()
        .filter_map(|i| {
            let agents: Vec<AgentId> = view
                .agents
                .iter()
                .filter(|a| a.state != StateWord::Ended && a.issue.as_deref() == Some(&i.id))
                .map(|a| a.id.clone())
                .collect();
            (!agents.is_empty() || i.stopped.is_some()).then(|| AtWork {
                summary: i.summary.clone(),
                version: i.version,
                id: i.id.clone(),
                title: i.title.clone(),
                stage: i.stage.clone(),
                column: i.column.clone(),
                status: i.status,
                loop_word: i.loop_word(),
                milestone: i.milestone.clone(),
                agents,
                stopped: i.stopped.clone(),
            })
        })
        .collect();
    let waiting = view
        .decisions
        .iter()
        .filter(|d| d.cost == Some(Cost::High))
        .filter(|d| d.overturned_to.is_none())
        .filter(|d| d.point.as_ref().is_none_or(|p| !p.passed))
        .filter(|d| project_of(&d.issue) == project.id.0)
        .filter(|d| own.iter().any(|i| i.id == d.issue))
        .cloned()
        .collect();
    ProjectSummary {
        project: Project {
            tracker: None,
            ..project.clone()
        },
        stages,
        writes: view
            .writes
            .iter()
            .filter(|w| w.project == project.id)
            .cloned()
            .collect(),
        milestones: view
            .milestones
            .iter()
            .filter(|m| m.project == project.id)
            .cloned()
            .collect(),
        at_work,
        waiting,
    }
}

/// What one connection hears besides the summary: the issues of the projects it follows, and the
/// detail of the issues it follows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Following {
    projects: BTreeSet<ProjectId>,
    lists: BTreeSet<ProjectId>,
    issues: BTreeSet<String>,
}

impl Following {
    pub fn follows_project(&self, project: &ProjectId) -> bool {
        self.projects.contains(project)
    }

    /// Starts hearing `what`.
    pub fn follow(&mut self, what: &Followed) {
        match what {
            Followed::Project(p) => self.projects.insert(p.clone()),
            Followed::List(p) => self.lists.insert(p.clone()),
            Followed::Issue(i) => self.issues.insert(i.to_string()),
        };
    }

    /// Stops hearing `what`.
    pub fn unfollow(&mut self, what: &Followed) {
        match what {
            Followed::Project(p) => self.projects.remove(p),
            Followed::List(p) => self.lists.remove(p),
            Followed::Issue(i) => self.issues.remove(&i.to_string()),
        };
    }

    /// Whether the item at `key` is heard: the summary always, an issue line while its project is
    /// followed, an issue's detail while it is.
    pub fn hears(&self, key: &Key) -> bool {
        match key {
            Key::Daemon
            | Key::Problems
            | Key::Machines
            | Key::Accounts
            | Key::Machine
            | Key::Project(_)
            | Key::Group(_)
            | Key::Agent(_)
            | Key::Notice(_) => true,
            Key::Tracker(id) => self.follows_project(id),
            Key::Issue(id) => self.projects.iter().any(|p| p.0 == project_of(id)),
            Key::Detail(id) => self.issues.contains(id),
            Key::List(p, _) => self.lists.contains(p),
        }
    }
}

#[cfg(test)]
#[path = "follow_tests.rs"]
pub(crate) mod tests;
