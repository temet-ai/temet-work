//! The loop's state as data for a front end and `status --json`. Times are milliseconds since
//! 1970, dates `YYYY-MM-DD`. Left out: agents' secret digests and limit marks, folder paths, a
//! plan's settings and repositories, the fix list, settings, rules and the waiting list.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::flow::{Flow, Kind, Place};
use crate::host;
use crate::ids::{AgentId, FolderId, GroupId, MachineId, MilestoneId, ProjectId};
use crate::model::{self, AgentState, CheckState, Cost, Point, PointState, Role, Stage, Step};
use crate::text;
use crate::world::World;

/// The state, with what is wrong now. Done issues are counted, not listed.
/// A field added to it is an `Option` or defaulted, an enum of words has an `Unknown` variant, and
/// a field whose form changes still reads its old form, so older and newer views both parse.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    /// The projects, by id.
    pub projects: Vec<Project>,
    /// Recent issue and milestone creations, in submission order per project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub writes: Vec<WriteLine>,
    /// The milestones of each project and area, by project or area and name.
    #[serde(default)]
    pub milestones: Vec<Milestone>,
    /// The groups, by id.
    pub groups: Vec<Group>,
    /// The issues that are not done, by project and key.
    pub issues: Vec<Issue>,
    /// How many issues are done.
    pub done: usize,
    /// The agents, by id, ended ones too.
    pub agents: Vec<Agent>,
    /// The decisions, by number.
    pub decisions: Vec<Decision>,
    /// What is wrong now, by where it came from.
    pub problems: BTreeMap<String, String>,
    /// Whether a person has held the daemon: it takes no issue, starts no investigation, and gives
    /// an issue with nothing merged no new agent, fix, review or merge until a person resumes it.
    /// False when the daemon does not send it.
    #[serde(default)]
    pub held: bool,
    /// When the hold began, in milliseconds since 1970; null while the daemon is
    /// not held, or when its log does not say.
    #[serde(default)]
    pub held_since: Option<u64>,
    /// The time of the last timed event the daemon applied, in milliseconds since 1970;
    /// each agent's `recent` ends with its minute. Null for a world replayed
    /// without times, and when the daemon does not send it.
    #[serde(default)]
    pub as_of_ms: Option<u64>,
    /// The name the daemon's own machine has in `machines`, agents and steps. Absent from a
    /// daemon whose machine has no name but `local`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub own_machine: Option<MachineId>,
    /// What came of the reviews and rulings, as the field `outcomes` of the
    /// view's JSON. Boxed, since a view travels inside every reply: the list
    /// costs a reply one pointer.
    #[serde(flatten)]
    pub judged: Box<Judged>,
    /// What the machine file lists: the projects, groups and agents a person changes with
    /// `temet-work project`, `group` and `agent`. Empty from a daemon that does not send it.
    #[serde(default)]
    pub machine: Box<crate::machine::MachineView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub machines: Vec<MachineLine>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<AccountLine>,
}

/// What came of the review verdicts and arbiter rulings, the part of a [`View`]
/// that follows its other fields.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judged {
    /// How many verdicts and rulings came to each outcome, by role and by the
    /// `[[agent]]` the agent ran as, over every issue the daemon holds, done ones
    /// too. Absent while none is settled, and when the daemon does not count them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub outcomes: Vec<OutcomeCount>,
}

/// How many verdicts (role reviewer) or rulings (role arbiter) by agents run as
/// one `[[agent]]` came to one outcome.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutcomeCount {
    /// `reviewer` for a verdict, `arbiter` for a ruling.
    pub role: String,
    /// The `[[agent]]` id the agent ran as; null for a person's verdict or
    /// ruling, and for an agent a person's or plan's setting made run something
    /// else.
    pub agent: Option<String>,
    /// What came of them.
    pub outcome: model::Outcome,
    /// How many.
    pub count: u64,
}

/// Every issue's outcome counts, summed by role, agent and outcome.
fn outcomes(world: &World) -> Vec<OutcomeCount> {
    let mut sums: BTreeMap<(model::Role, Option<&str>, model::Outcome), u64> = BTreeMap::new();
    for c in world.issues.values().flat_map(|i| &i.outcomes) {
        *sums
            .entry((c.role, c.ran_as.as_deref(), c.outcome))
            .or_default() += c.count;
    }
    sums.into_iter()
        .map(|((role, agent, outcome), count)| OutcomeCount {
            role: role.name().to_string(),
            agent: agent.map(str::to_string),
            outcome,
            count,
        })
        .collect()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackerState {
    pub read_ms: Option<u64>,
    pub failed: Option<ReadFailure>,
    pub held_until_ms: Option<u64>,
    pub reading: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadFailure {
    pub why: String,
    pub since_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineLine {
    pub name: MachineId,
    #[serde(rename = "sessions", alias = "slots")]
    pub slots: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commands: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_holders: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accept: Option<Vec<String>>,
    pub holders: Vec<String>,
    pub disk_limit_gb: Option<u64>,
    pub disk_free_bytes: Option<u64>,
    pub answered_ms: Option<u64>,
    pub reached: bool,
}

pub fn reached(read_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(read_ms) <= 180_000
}

pub(crate) fn machines(world: &World) -> Vec<MachineLine> {
    let mut names = std::collections::BTreeSet::from_iter(world.disk_machines());
    names.extend(world.listings.keys().cloned());
    names.extend(world.slots.keys().cloned());
    names.extend(world.held_slots().map(|s| s.machine.clone()));
    names.extend(
        world
            .agents
            .values()
            .filter(|a| a.state != model::AgentState::Ended)
            .map(|a| a.machine.clone()),
    );
    names.extend(world.disk_limits.keys().cloned());
    names
        .into_iter()
        .map(|name| {
            let disk = world.disk_free.get(&name);
            MachineLine {
                slots: world.slots.get(&name).and_then(|m| m.sessions),
                commands: world.slots.get(&name).and_then(|m| m.commands),
                accept: world
                    .slots
                    .get(&name)
                    .and_then(|m| m.accept.as_ref())
                    .map(|ps| ps.iter().map(ToString::to_string).collect()),
                holders: world.holders(&name, false),
                command_holders: world.holders(&name, true),
                disk_limit_gb: world.disk_limits.get(&name).copied(),
                disk_free_bytes: disk.map(|d| d.free_bytes),
                answered_ms: disk.map(|d| d.read_ms),
                reached: disk.is_some_and(|d| reached(d.read_ms, world.clock.now_ms)),
                name,
            }
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub line: String,
    pub retry_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountLine {
    #[serde(flatten)]
    pub account: model::Account,
    pub failing: Option<Failure>,
    pub waiting: usize,
    pub next_continue_ms: Option<u64>,
    pub recovering: bool,
}

fn accounts(world: &World) -> Vec<AccountLine> {
    let mut lines = BTreeMap::new();
    let line = |account: model::Account| {
        let failing = world.health.get(&account).and_then(|h| {
            Some(Failure {
                line: without_paths(world, &crate::redact::text(&h.line)),
                retry_ms: h.retry_ms?,
            })
        });
        let quota = world.quotas.get(&crate::quota::Key::new(
            &account.runtime,
            account.name.as_deref(),
        ));
        AccountLine {
            account,
            failing,
            waiting: 0,
            next_continue_ms: quota.map(|q| q.retry_ms),
            recovering: quota.is_some_and(|q| q.probe.is_some() || q.agent.is_some()),
        }
    };
    for account in world.health.keys() {
        lines.insert(account.clone(), line(account.clone()));
    }
    for a in world
        .agents
        .values()
        .filter(|a| a.state != AgentState::Ended)
    {
        let Some(key) = world.account_of(a) else {
            continue;
        };
        let entry = lines.entry(key.clone()).or_insert_with(|| line(key));
        if a.state.on_limit() {
            entry.waiting += 1;
            if let Some(at) = world.quota_continue_ms(a) {
                entry.next_continue_ms = Some(entry.next_continue_ms.map_or(at, |old| old.min(at)));
            }
        }
    }
    lines.into_values().collect()
}

/// A creation shown beside its project's milestones.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriteLine {
    pub id: String,
    pub project: ProjectId,
    pub kind: String,
    pub title: String,
    pub milestone: Option<MilestoneId>,
    #[serde(flatten)]
    pub state: WriteState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum WriteState {
    Pending,
    Done {
        made: u64,
    },
    Failed {
        why: String,
    },
    #[serde(other)]
    Unknown,
}

fn write_lines(world: &World) -> Vec<WriteLine> {
    use crate::write::{Progress, SHOWN_MS, Write, Written, tracks};
    let now = world.activity.as_of_ms().unwrap_or(world.clock.now_ms);
    let mut rows = Vec::new();
    for (id, w) in &world.writes {
        if w.finished_ms
            .is_some_and(|at| now.saturating_sub(at) >= SHOWN_MS)
        {
            continue;
        }
        let (title, milestone) = match &w.write {
            Write::Issue {
                title,
                milestone: None,
                milestone_name,
                ..
            } => (title, milestone_name.as_deref().map(MilestoneId::new)),
            Write::Milestone { title, .. } => (title, None),
            _ => continue,
        };
        let state = match &w.progress {
            Progress::Pending => WriteState::Pending,
            Progress::Done {
                done:
                    Written::Issue { issue: made, .. }
                    | Written::Milestone {
                        milestone: made, ..
                    },
            } => WriteState::Done { made: *made },
            Progress::Done { .. } => continue,
            Progress::Failed { why, .. } => WriteState::Failed {
                why: without_paths(world, &crate::redact::text(why)),
            },
        };
        for p in world.projects.values().filter(|p| tracks(p, &w.repo)) {
            rows.push((
                w.accepted,
                WriteLine {
                    id: id.clone(),
                    project: p.id.clone(),
                    kind: w.write.kind().into(),
                    title: title.clone(),
                    milestone: milestone.clone(),
                    state: state.clone(),
                },
            ));
        }
    }
    rows.sort_by(|(a, x), (b, y)| (&x.project, a).cmp(&(&y.project, b)));
    rows.into_iter().map(|(_, line)| line).collect()
}

/// A project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Its id.
    pub id: ProjectId,
    /// Its tracker's name for it; none when its issues come from its area.
    pub tracker_name: Option<String>,
    /// The configured tracker service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracker: Option<TrackerState>,
    /// The web address of its issues, from its tracker; none when its issues
    /// come from its area, or its tracker cannot say.
    pub issues_url: Option<String>,
    /// The web address of its code, from its code host; none when the code host
    /// cannot say.
    pub code_url: Option<String>,
    /// The area it is in; none for a project outside an area.
    pub area: Option<Area>,
    /// How many of its issues are done; `issues` leaves them out, so a front end
    /// counts its other stages from there and this one from here. Zero in a view
    /// from a daemon that does not send it.
    #[serde(default)]
    pub done: usize,
    /// The state of its channel, where its tracker or code host pushes word
    /// that something changed; none when no channel is followed. Absent in a
    /// view from a daemon that does not send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<model::Channel>,
    /// The project's board columns, in flow order.
    #[serde(default)]
    pub stages: Vec<ProjectStage>,
    /// Its schedules and the person's for it, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub schedules: Vec<crate::schedule::Summary>,
    /// Each session stage's warm session; empty for a project that keeps none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warm: Vec<crate::warm::Line>,
}

/// A stage declared in the project's flow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectStage {
    #[serde(default)]
    pub column: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    pub name: String,
    pub kind: StageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// The work a flow stage does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageKind {
    Session,
    Review,
    Merge,
    Run,
    #[serde(other)]
    Unknown,
}

impl From<Kind> for StageKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Session => Self::Session,
            Kind::Review => Self::Review,
            Kind::Merge => Self::Merge,
            Kind::Run => Self::Run,
        }
    }
}

/// The area a project is in.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    /// Its id.
    pub id: ProjectId,
    /// Its name as shown.
    pub name: String,
    /// The web address of its own issues, from its tracker; none for an area
    /// whose projects keep their own, or whose tracker cannot say.
    pub issues_url: Option<String>,
}

/// A milestone of a project or area: one an issue names, or an open one its
/// tracker lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Milestone {
    /// The project or area it is in.
    pub project: ProjectId,
    /// Its name.
    pub id: MilestoneId,
    /// Whether the tracker lists it as open.
    #[serde(default)]
    pub listed: bool,
    /// How many of its issues are done.
    pub done: usize,
    /// How many issues it has, done ones too. An issue closed in the tracker
    /// before temet-work first synced it is not counted.
    pub total: usize,
    /// Its due date as `YYYY-MM-DD`; none when its tracker gives none or does
    /// not list it as open.
    pub due: Option<String>,
    /// How a person ran it: its state, since when, the stage a run goes up to and the times set
    /// for an action. With its group, from a daemon that does not send it.
    #[serde(default)]
    pub run: crate::milestone_run::MilestoneRun,
}

/// A group.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    /// Its id.
    pub id: GroupId,
    /// A name a person gave it.
    pub name: String,
    /// The projects it names, as the text form lists them.
    pub projects: Vec<ProjectId>,
    /// The milestones it works on, most important first; empty for every one.
    pub milestones: Vec<MilestoneId>,
    /// How many issues it refines at once.
    pub refining_at_once: usize,
    /// Whether the configuration no longer lists it and its issues in the loop
    /// are finishing; left out while it is listed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub leaving: bool,
    /// The stages it does, in the order an issue meets them (`refine`,
    /// `author`, `review`, `arbitrate`, `investigate`): every one for a group
    /// from an older log. Empty in a view from a daemon that does not send it.
    #[serde(default)]
    pub does: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopState {
    #[default]
    None,
    Going,
    At,
    Past,
    #[serde(other)]
    Unknown,
}

/// A condition that keeps an issue from advancing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WaitKind {
    Readiness,
    ComparingPlans,
    OutOfScope,
    Blocker,
    Milestone,
    Held,
    Stopped,
    Slot,
    Disk,
    BranchInUse,
    BugTest,
    MainRed,
    MissingInput,
    PersonMerge,
    PersonIntake,
    WorkflowManual,
    WorkflowStop,
    NoGroup,
    #[serde(other)]
    Unknown,
}

/// One reason an issue waits and the words a client can show.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wait {
    pub kind: WaitKind,
    pub words: String,
}

fn deserialize_waits<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Vec<Wait>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Sent {
        One(String),
        Many(Vec<Wait>),
    }
    Ok(match Option::<Sent>::deserialize(deserializer)? {
        None => Vec::new(),
        Some(Sent::One(words)) => vec![Wait {
            kind: WaitKind::Unknown,
            words,
        }],
        Some(Sent::Many(waits)) => waits,
    })
}

/// An open dependency and its loop stage, absent until synced.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dependency {
    pub id: String,
    pub stage: Option<StageWord>,
}

/// The view of one issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_detail: Option<crate::summary::Summary>,
    /// The revision of the issue shown here.
    #[serde(default)]
    pub version: u64,
    /// Session requests, completed review rounds and allocated worktree space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub work_health: Option<crate::work_health::WorkHealth>,
    /// The effective settings for its stage roles.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<crate::role_choice::RoleChoice>,
    /// The runtimes this build offers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<crate::role_choice::Offer>,
    /// `project#key`, as commands take it.
    pub id: String,
    /// Its title.
    pub title: String,
    /// The project's stage name, or new or done outside the flow.
    pub stage: String,
    /// Its column in the project's flow board.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<String>,
    /// Its current status.
    #[serde(default)]
    pub status: StatusWord,
    /// How it closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub close_kind: Option<CloseKind>,
    /// Its stage rows in flow order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stages: Vec<StageRow>,
    /// Only sent on a subscription to this issue's detail.
    #[serde(skip)]
    pub editor: Option<crate::workflow::EditableWorkflow>,
    /// The loop state within the stage.
    #[serde(default)]
    pub loop_word: StageWord,
    /// Where it is, in the text form's words: the round, and whether it left its
    /// group's scope.
    pub stage_text: String,
    /// Its milestone, if any.
    pub milestone: Option<MilestoneId>,
    /// The group that took it.
    pub group: Option<GroupId>,
    /// The issues that must be done first, each as `project#key`.
    pub depends_on: Vec<String>,
    /// Its latest review round; 0 before its first review.
    pub round: u8,
    /// Its pull requests, in the order their repositories merge.
    pub pulls: Vec<Pull>,
    /// Whether the review approved the current change.
    pub review_ok: bool,
    /// Whether CI passed on the current change; none until it finishes. CI's
    /// job names are not the plan's checks, so this marks no check.
    pub checks_ok: Option<bool>,
    /// The agents on it, ended ones too.
    pub agents: Vec<AgentId>,
    /// When it last changed, in milliseconds since 1970; none when no event
    /// with a time has changed it since the daemon's log began holding them.
    pub updated_ms: Option<u64>,
    /// Its plan's checks, in the plan's order; none before it has a plan.
    #[serde(default)]
    pub checks: Vec<Check>,
    /// The checks a person holds it to, given with `temet-work refine` and kept
    /// apart from the plan, in the order given; none in a view from a daemon
    /// that has no refine.
    #[serde(default)]
    pub person_checks: Vec<PersonCheck>,
    /// Its review rounds, in the order they finished.
    #[serde(default)]
    pub reviews: Vec<Review>,
    /// The stages a person may move it to with `move`, in the loop's order, as
    /// [`World::may_move`] allows. Empty when every move is refused, and when the
    /// daemon has no `move`.
    #[serde(default)]
    pub moves: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub move_lanes: Vec<StageWord>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub skipped: std::collections::BTreeMap<String, Vec<u8>>,
    /// The first agent a person stopped on it since it last started, while no
    /// agent starts on it until a person starts it again. Null when it is not
    /// stopped, and when the daemon has no stop.
    #[serde(default)]
    pub stopped: Option<AgentId>,
    /// When that agent was stopped, in milliseconds since 1970; null when the
    /// issue is not stopped, or when the daemon's log does not say.
    #[serde(default)]
    pub stopped_since: Option<u64>,
    /// The agents a person may assign to it now, by the rule `assign` checks
    /// ([`World::assignment`]); empty from a daemon that does not send it.
    #[serde(default)]
    pub assignable: Vec<AgentId>,
    /// Each reason this issue waits for its next stage.
    #[serde(default, deserialize_with = "deserialize_waits")]
    pub waits: Vec<Wait>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow_stop: Option<String>,
    #[serde(default)]
    pub workflow_stop_state: StopState,
    /// Direct open blockers, as `project#key`.
    #[serde(default)]
    pub open_blockers: Vec<String>,
    /// All open dependencies, nearest first, in a full view or a followed issue's detail.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dependency_chain: Vec<Dependency>,
    /// The notes on it, oldest first, each text cut at 1,000 characters
    /// (`temet-work notes ISSUE` prints them whole); none from a daemon that
    /// has no notes.
    #[serde(default)]
    pub notes: Vec<NoteLine>,
    /// The issue's latest twenty steps, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::model::IssueStep>,
    /// What its ended agents used, by role, then runtime and model (the last
    /// reading each logged, [`crate::Event::AgentUsed`]); empty while none has
    /// ended with a reading, and in a view from a daemon that does not send it.
    #[serde(default)]
    pub used: Vec<crate::used::RoleUse>,
    /// The messages its agents sent each other (`temet-work tell`), oldest
    /// first, each text cut at 1,000 characters (`temet-work issue ISSUE`
    /// prints them whole); none from a daemon that has no messages.
    #[serde(default)]
    pub messages: Vec<MessageLine>,
    /// Newest peer questions with their linked replies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub peer_questions: Vec<PeerQuestionLine>,
}

/// An issue's status for the issue line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StatusWord {
    New,
    Busy,
    Waiting,
    Blocked,
    Done,
    #[default]
    #[serde(other)]
    Unknown,
}

/// How an issue closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseKind {
    Merged,
    ClosedWithFinding,
    ClosedByPerson,
    #[serde(other)]
    Unknown,
}

/// How a stage row is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageLook {
    Done,
    Next,
    Working,
    Waiting,
    NeedsPerson,
    #[serde(other)]
    Unknown,
}

/// The state of one flow stage for an issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageRowState {
    Skipped,
    Done,
    Next,
    Working,
    Idle,
    Waiting,
    Blocked,
    Errored,
    Stopped,
    NeedsPerson,
    #[serde(other)]
    Unknown,
}

/// A flow stage as it applies to one issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageRow {
    #[serde(default)]
    pub can_start: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_refusal: Option<String>,
    #[serde(default)]
    pub column: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    pub stage: String,
    pub state: StageRowState,
    pub look: StageLook,
    /// The loop stage whose runs belong to this row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history: Option<StageWord>,
    #[serde(default)]
    pub round: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_back_from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

/// A message between two agents of an issue, as the view carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageLine {
    /// Its number on the issue, from 1.
    pub n: u32,
    /// The agent that sent it.
    pub from: AgentId,
    /// The sender's role.
    pub from_role: String,
    /// The role it is for.
    pub to: String,
    /// The agent it reached; null until it has.
    pub heard_by: Option<AgentId>,
    /// Why it cannot reach its role; null while it can, or once it has.
    pub not_heard: Option<String>,
    /// Its first 1,000 characters.
    pub text: String,
    /// Whether its text is longer than `text`.
    pub cut: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PeerQuestionLine {
    pub n: u32,
    pub question: MessageLine,
    pub answer: Option<MessageLine>,
    pub closed: Option<String>,
}

impl MessageLine {
    /// The message as the view carries it.
    pub fn of(m: &crate::model::Message) -> Self {
        let mut chars = m.text.chars();
        let text: String = chars.by_ref().take(1000).collect();
        Self {
            n: m.n,
            from: m.from.clone(),
            from_role: if m.change.is_some() && m.from.0 == "person/client" {
                "person/client".into()
            } else {
                m.from_role.name().into()
            },
            to: m.to.name().to_string(),
            heard_by: m.heard_by.clone(),
            not_heard: m.not_heard.clone(),
            text,
            cut: chars.next().is_some(),
        }
    }
}

/// A note on an issue, as the view carries it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteLine {
    /// Its id.
    pub id: String,
    /// `result`, `finding`, `tried` or `handoff`.
    pub kind: String,
    /// The agent that wrote it; null for a person or an outside client.
    pub by: Option<AgentId>,
    /// The stage that wrote it, when a loop agent did.
    pub stage: Option<String>,
    /// The issue's latest review round when it was written.
    pub round: Option<u8>,
    /// When it was written, in milliseconds since 1970; 0 when the log does
    /// not say.
    pub at_ms: u64,
    /// Its first 1,000 characters.
    pub text: String,
    /// Whether its text is longer than `text`.
    pub cut: bool,
}

impl NoteLine {
    /// The note as the view carries it.
    pub fn of(n: &crate::model::Note) -> Self {
        let mut chars = n.text.chars();
        let text: String = chars.by_ref().take(1000).collect();
        Self {
            id: n.id.clone(),
            kind: n.kind.name().to_string(),
            by: n.by.clone(),
            stage: n.stage.clone(),
            round: n.round,
            at_ms: n.at_ms,
            text,
            cut: chars.next().is_some(),
        }
    }
}

/// One of the checks a person holds an issue to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonCheck {
    /// What is true when the issue is done.
    pub done_when: String,
    /// What proves it; empty when the person named nothing.
    #[serde(default)]
    pub proven_by: String,
}

/// One of a plan's checks.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Check {
    /// The line from the issue.
    pub done_when: String,
    /// The test or command that proves it.
    pub proven_by: String,
    /// Where it stands, as `passed`, `running`, `waiting` or `failed`; null when
    /// the log holds none, as for a plan from an older log.
    pub state: Option<CheckState>,
}

/// One finished review round. It also reads the form of a daemon whose points
/// were bare strings, with the author's replies in a list beside them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SentReview")]
pub struct Review {
    /// The round, from 1.
    pub round: u8,
    /// The reviewer working on the issue when it finished; none when none was.
    pub reviewer: Option<AgentId>,
    /// What it said.
    pub verdict: VerdictWord,
    /// What a block asked to change, in its order; empty for an approval.
    pub points: Vec<ReviewPoint>,
}

/// A [`Review`] as any daemon has sent it: what is read before it becomes one.
/// The view's rule for an added field holds here.
#[derive(Deserialize)]
struct SentReview {
    round: u8,
    reviewer: Option<AgentId>,
    verdict: VerdictWord,
    points: Vec<SentPoint>,
    /// The replies to the points, in their order, from a daemon whose points
    /// were bare strings; a point of today's form holds its own.
    #[serde(default)]
    replies: Vec<String>,
}

/// A review point in either form a daemon has sent.
#[derive(Deserialize)]
#[serde(untagged)]
enum SentPoint {
    Text(String),
    Point(ReviewPoint),
}

impl From<SentReview> for Review {
    fn from(sent: SentReview) -> Self {
        let mut replies = sent.replies.into_iter();
        Self {
            round: sent.round,
            reviewer: sent.reviewer,
            verdict: sent.verdict,
            points: sent
                .points
                .into_iter()
                .map(|point| {
                    let reply = replies.next();
                    match point {
                        SentPoint::Text(text) => ReviewPoint {
                            text,
                            reply,
                            state: None,
                        },
                        SentPoint::Point(point) => point,
                    }
                })
                .collect(),
        }
    }
}

/// One thing a block asked to change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewPoint {
    /// What to change.
    pub text: String,
    /// The author's reply, sent with the first ready after the block; null
    /// until then, and in an older log.
    pub reply: Option<String>,
    /// Whether the next round counts it as dealt with, as `open` or
    /// `resolved`: open until that round judges it. Null for a round from an
    /// older log.
    pub state: Option<PointState>,
}

/// A review round's verdict, as one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerdictWord {
    /// The change is good.
    Approve,
    /// The change needs work.
    Block,
    /// A word this build lacks, from a newer daemon.
    #[serde(other)]
    Unknown,
}

/// One repository's pull request for an issue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pull {
    /// The repository.
    pub repo: ProjectId,
    /// Its number on the code host.
    pub number: String,
    /// Whether it has merged.
    pub merged: bool,
    /// Its address on the code host, only on the pull request a person is to
    /// merge next ([`World::person_to_merge`]) and when the host gave its
    /// repository's address; null otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Where an issue is in the loop, as one word. They sort in the loop's order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageWord {
    /// [`Stage::New`].
    New,
    /// [`Stage::Refining`].
    Refining,
    /// [`Stage::Ready`].
    Ready,
    /// [`Stage::Working`].
    Working,
    /// [`Stage::InReview`].
    InReview,
    /// [`Stage::Fixing`].
    Fixing,
    /// [`Stage::Arbitration`].
    Arbitration,
    /// [`Stage::Merging`].
    Merging,
    /// [`Stage::Done`].
    Done,
    /// A word this build lacks, from a newer daemon. It sorts after the others.
    #[default]
    #[serde(other)]
    Unknown,
}

impl Issue {
    pub fn board_moves(&self) -> impl Iterator<Item = (StageWord, &str)> {
        self.moves.iter().enumerate().filter_map(|(n, name)| {
            let word = if self.move_lanes.is_empty() {
                match name.as_str() {
                    "plan" => StageWord::New,
                    "implement" => StageWord::Ready,
                    _ => StageWord::parse(name).ok()?,
                }
            } else {
                *self.move_lanes.get(n)?
            };
            (word != StageWord::Unknown
                && self.move_lanes.iter().filter(|w| **w == word).count() <= 1)
                .then_some((word, name.as_str()))
        })
    }

    pub fn loop_moves(&self) -> impl Iterator<Item = StageWord> + '_ {
        self.board_moves().map(|(word, _)| word)
    }

    /// The loop state, including the word in `stage` on older views.
    pub fn loop_word(&self) -> StageWord {
        match self.loop_word {
            StageWord::Unknown => StageWord::parse(&self.stage).unwrap_or_default(),
            word => word,
        }
    }
}

impl StageWord {
    /// Every word this build knows, in the loop's order.
    pub const ALL: [StageWord; 9] = [
        Self::New,
        Self::Refining,
        Self::Ready,
        Self::Working,
        Self::InReview,
        Self::Fixing,
        Self::Arbitration,
        Self::Merging,
        Self::Done,
    ];

    /// The word as the view, `move` and the command line spell it (`in_review`).
    pub fn name(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Refining => "refining",
            Self::Ready => "ready",
            Self::Working => "working",
            Self::InReview => "in_review",
            Self::Fixing => "fixing",
            Self::Arbitration => "arbitration",
            Self::Merging => "merging",
            Self::Done => "done",
            Self::Unknown => "unknown",
        }
    }

    /// Every word this build knows, as `move` lists them in a refusal.
    pub fn listed() -> String {
        Self::ALL.map(Self::name).join(", ")
    }

    /// Reads a word as [`StageWord::name`] spells it, or says which words there are.
    pub fn parse(s: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|w| w.name() == s)
            .ok_or_else(|| format!("no stage {s}; the stages are {}", Self::listed()))
    }
}

impl From<Stage> for StageWord {
    fn from(stage: Stage) -> Self {
        match stage {
            Stage::New => Self::New,
            Stage::Refining => Self::Refining,
            Stage::Ready => Self::Ready,
            Stage::Working => Self::Working,
            Stage::InReview { .. } => Self::InReview,
            Stage::Fixing { .. } => Self::Fixing,
            Stage::Arbitration { .. } => Self::Arbitration,
            Stage::Merging => Self::Merging,
            Stage::Done => Self::Done,
        }
    }
}

fn no_refusals(n: &u32) -> bool {
    *n == 0
}

/// One agent session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal: Option<String>,
    #[serde(default)]
    pub may_resume: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_reason: Option<String>,
    #[serde(default, skip_serializing_if = "no_refusals")]
    pub refusals: u32,
    /// Its id.
    pub id: AgentId,
    /// The group it belongs to.
    pub group: GroupId,
    /// What it does, in one lower-case word ([`model::Role::name`]).
    pub role: String,
    /// The issue it works on, as `project#key`, if any.
    pub issue: Option<String>,
    /// The machine it runs on.
    pub machine: MachineId,
    /// The work folder it runs in, if any.
    pub folder: Option<FolderId>,
    /// What it is doing, in a fixed word.
    pub state: StateWord,
    /// What it is doing, in the text form's words.
    pub state_text: String,
    /// Its start number: a later agent has a larger one.
    pub started: u64,
    /// When the session started, in milliseconds since 1970.
    #[serde(default)]
    pub started_ms: Option<u64>,
    /// The effort it was started with.
    #[serde(default)]
    pub effort: Option<String>,
    /// The runtime it was started with; none for an agent from an older log.
    pub runtime: Option<String>,
    /// The model it was started with; none when its settings named none, or for
    /// an agent from an older log.
    pub model: Option<String>,
    /// The agent whose program was lost and whose session this one carries on;
    /// none for an agent started fresh.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed_from: Option<AgentId>,
    /// The name of the account it was started under; none for the daemon's own
    /// sign-in. Its folder is not sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Whether a person stopped it (`temet-work stop AGENT`), whatever state it
    /// is in now. False in a view from a daemon that has no stop.
    #[serde(default)]
    pub stopped_by_person: bool,
    /// When a person stopped it, in milliseconds since 1970; null when no
    /// person did, or when the daemon's log does not say.
    #[serde(default)]
    pub stopped_at: Option<u64>,
    /// Whether a person put it on its issue (`temet-work assign`).
    #[serde(default)]
    pub assigned: bool,
    /// Whether a person took it off `issue` (`temet-work unassign`) and it has
    /// not ended yet: it no longer works on the issue and is being stopped.
    #[serde(default)]
    pub unassigned: bool,
    /// Its own line on what it is doing, without work folders' paths: a working
    /// agent's line, a blocked agent's reason or an errored agent's line. Null
    /// for an idle or ended agent, an empty line, or when the daemon does not send it.
    #[serde(default)]
    pub activity: Option<String>,
    /// When its state word last changed, in milliseconds since 1970; a new line from a
    /// working agent does not change it. Null when that event had no time, and
    /// when the daemon does not send it.
    #[serde(default)]
    pub state_since_ms: Option<u64>,
    /// Its state in each of the last 30 minutes, oldest first, ending with `as_of_ms`'s: the one
    /// most needing a person (blocked, errored, working, idle, ended), null before it started.
    /// Empty when the view has no time, and when the daemon does not send it.
    #[serde(default)]
    pub recent: Vec<Option<StateWord>>,
    /// How full its context is, from the latest reading of its session; null
    /// until it has been read, when its runtime has no reader or its session
    /// says nothing, and in a view from a daemon that does not send it.
    #[serde(default)]
    pub context: Option<Context>,
    /// What it has used, from the same reading; null whenever `context` is.
    #[serde(default)]
    pub usage: Option<Usage>,
}

/// How full an agent's context is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Context {
    /// The tokens in it now.
    pub tokens: u64,
    /// The model's context window; null when it is not known.
    pub window: Option<u64>,
}

/// What an agent has used.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens in all, cached input included.
    pub tokens: u64,
    /// What it has cost, in cents of a US dollar; only where its runtime
    /// reports a cost while the session runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_cents: Option<u64>,
}

/// What an agent is doing, as one word.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateWord {
    /// [`AgentState::Working`].
    Working,
    /// [`AgentState::Idle`].
    Idle,
    /// [`AgentState::Blocked`].
    Blocked,
    /// [`AgentState::Errored`].
    Errored,
    /// [`AgentState::Ended`].
    Ended,
    /// A word this build lacks, from a newer daemon. It sorts after the others.
    #[serde(other)]
    Unknown,
}

impl From<&AgentState> for StateWord {
    fn from(state: &AgentState) -> Self {
        match state {
            AgentState::Working { .. } => Self::Working,
            AgentState::Idle => Self::Idle,
            AgentState::Blocked { .. } => Self::Blocked,
            AgentState::Errored { .. } => Self::Errored,
            AgentState::Ended => Self::Ended,
            AgentState::Unknown => Self::Unknown,
        }
    }
}

/// A choice an agent made. Options are numbered from 1, as the text form lists
/// them and `overturn` takes them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    /// Its number.
    pub id: u64,
    /// The issue it is about, as `project#key`.
    pub issue: String,
    /// The agent that made it.
    pub by: AgentId,
    /// The question, in a line.
    pub question: String,
    /// The options weighed; the first is number 1.
    pub options: Vec<String>,
    /// The number of the option taken.
    pub chosen: usize,
    /// Why.
    pub reason: String,
    /// The number of the option a person chose instead, once overturned.
    pub overturned_to: Option<usize>,
    /// Why the person overturned it; empty until then.
    pub overturn_reason: String,
    /// What overturning it costs, as `low`, `medium` or `high`; none only for a
    /// ruling from an older log.
    pub cost: Option<Cost>,
    /// The point after which overturning it costs more; none only for a ruling
    /// from an older log. No time is given for it: nothing knows when a merge
    /// will happen.
    pub point: Option<DecisionPoint>,
}

/// The point after which overturning a decision costs more.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecisionPoint {
    /// Which point, as a word: `merge`, its issue's merge.
    pub at: Point,
    /// Whether its issue is past it.
    pub passed: bool,
}

/// Whether `event` can change what [`View::new`] shows, leaving out the fields
/// that follow the time (`as_of_ms` and each agent's recent series): false for a
/// client's lease, record or text write, true for every other kind.
#[must_use]
pub fn shows(event: &crate::event::Event) -> bool {
    use crate::event::Event;
    !matches!(
        event,
        Event::LeaseTaken { .. }
            | Event::LeaseGiven { .. }
            | Event::LeaseLapsed { .. }
            | Event::RecordSet { .. }
            | Event::RecordRemoved { .. }
            | Event::TextKept { .. }
            | Event::NoticeChanged { .. }
    )
}

impl View {
    /// The view of `world`, with what is wrong now.
    pub fn new(world: &World, problems: &BTreeMap<String, String>) -> Self {
        Self::with_tracker_reads(world, problems, &BTreeMap::new())
    }

    pub(crate) fn with_tracker_reads(
        world: &World,
        problems: &BTreeMap<String, String>,
        reads: &BTreeMap<ProjectId, TrackerState>,
    ) -> Self {
        let _graphs = crate::milestone_run::GraphPass::begin();
        let _memo = crate::memo::ReadPass::begin(world);
        let mut pass = crate::workflow::Pass::default();
        let mut flows: BTreeMap<_, _> = world
            .projects
            .keys()
            .map(|id| (id, world.project_flow(id)))
            .collect();
        let mut work = world.work_health();
        let roster = world.roster();
        Self {
            machines: machines(world),
            accounts: accounts(world),
            projects: world
                .projects
                .values()
                .map(|p| Project {
                    schedules: world.schedule_summaries(&p.id, problems),
                    ..project(world, p, &flows[&p.id], reads.get(&p.id))
                })
                .collect(),
            writes: write_lines(world),
            milestones: milestones(world),
            groups: world.groups.values().map(group).collect(),
            issues: world
                .issues
                .values()
                .filter(|i| i.stage != Stage::Done)
                .map(|i| {
                    let flow = flows
                        .entry(&i.id.project)
                        .or_insert_with(|| world.project_flow(&i.id.project));
                    issue(
                        world,
                        i,
                        world.flow_for_view(i, flow, &mut pass),
                        work.remove(&i.id),
                    )
                })
                .collect(),
            done: world
                .issues
                .values()
                .filter(|i| i.stage == Stage::Done)
                .count(),
            agents: world
                .agents
                .values()
                .filter(|a| world.open_agent(a))
                .map(|a| agent(world, a, world.may_resume(&a.id, &roster).err()))
                .collect(),
            decisions: world
                .decisions
                .values()
                .map(|d| decision(world, d))
                .collect(),
            problems: shown(world, problems),
            held: world.held,
            held_since: world.held_since,
            as_of_ms: world.activity.as_of_ms(),
            own_machine: world.here.clone(),
            judged: Box::new(Judged {
                outcomes: outcomes(world),
            }),
            machine: Box::new(crate::machine::MachineView::of(world)),
        }
    }
}

/// Every milestone an issue names and every open one a tracker lists, by
/// project or area and name, with its issues counted.
fn milestones(world: &World) -> Vec<Milestone> {
    let mut counts: BTreeMap<(&ProjectId, &MilestoneId), (usize, usize)> = BTreeMap::new();
    for (source, listed) in &world.milestones {
        for m in listed.keys() {
            counts.entry((source, m)).or_default();
        }
    }
    for i in world.issues.values() {
        if let Some(m) = &i.milestone {
            let (done, total) = counts.entry((&i.id.project, m)).or_default();
            *total += 1;
            if i.stage == Stage::Done {
                *done += 1;
            }
        }
    }
    counts
        .into_iter()
        .map(|((project, id), (done, total))| Milestone {
            listed: world
                .milestones
                .get(project)
                .is_some_and(|ms| ms.contains_key(id)),
            due: world
                .milestones
                .get(project)
                .and_then(|listed| listed.get(id)?.due.clone()),
            project: project.clone(),
            id: id.clone(),
            done,
            total,
            run: world
                .milestone_runs
                .get(&(project.clone(), id.clone()))
                .cloned()
                .unwrap_or_default(),
        })
        .collect()
}

/// The problem lines for the view, without work folders' paths. The host's lines
/// for stopped agents name the folder each runs in, so they are written again
/// without it; one for an agent that has since left that state is dropped.
fn shown(world: &World, problems: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let stopped: BTreeMap<String, String> = world
        .agents
        .values()
        .filter_map(|a| host::stopped(world, a, String::new))
        .collect();
    problems
        .iter()
        .filter_map(|(key, line)| {
            let line = if host::of_a_stopped_agent(key) {
                stopped.get(key)?
            } else {
                line
            };
            Some((key.clone(), without_paths(world, line)))
        })
        .collect()
}

/// `line` with each work folder's path in it written as `folder ID`. A path that
/// is a bare name, such as `work`, is a word like any other, so it is replaced
/// only where a part says it cannot trust it.
pub(crate) fn without_paths(world: &World, line: &str) -> String {
    if !line.contains('/') && !line.contains("cannot trust ") {
        return line.to_string();
    }
    let mut folders: Vec<(&model::Folder, &str)> = world
        .folders
        .values()
        .flat_map(|f| {
            [
                Some((f, f.path.as_str())),
                f.work.as_deref().map(|w| (f, w)),
            ]
        })
        .flatten()
        .collect();
    folders.sort_by_key(|(_, p)| std::cmp::Reverse(p.len()));
    let mut line = line.to_string();
    for (f, shown) in folders {
        let named = format!("folder {}", f.id);
        let path = shown.trim_end_matches('/');
        if path.contains('/') {
            line = line.replace(path, &named);
        } else {
            for after in [":", " on "] {
                line = line.replace(
                    &format!("cannot trust {}{after}", shown),
                    &format!("cannot trust {named}{after}"),
                );
            }
        }
    }
    line
}

fn project(
    world: &World,
    p: &model::Project,
    flow: &Flow,
    tracker: Option<&TrackerState>,
) -> Project {
    let address = |id: &ProjectId| world.addresses.get(id).cloned().unwrap_or_default();
    let own = address(&p.id);
    Project {
        id: p.id.clone(),
        tracker: tracker.cloned().map(|mut state| {
            if let Some(failed) = &mut state.failed {
                failed.why = without_paths(world, &crate::redact::text(&failed.why));
            }
            state
        }),
        tracker_id: (!p.tracker.is_empty()).then(|| p.tracker.clone()),
        tracker_name: (!p.tracker.is_empty()).then(|| p.name.clone()),
        issues_url: own.issues.filter(|_| !p.tracker.is_empty()),
        code_url: own.code,
        area: world
            .areas
            .values()
            .find(|a| a.projects.contains(&p.id))
            .map(|a| Area {
                id: a.id.clone(),
                name: a.name.clone(),
                issues_url: address(&a.id).issues.filter(|_| !a.tracker.is_empty()),
            }),
        done: world
            .issues
            .values()
            .filter(|i| i.id.project == p.id && i.stage == Stage::Done)
            .count(),
        channel: world.channels.get(&p.id).copied(),
        schedules: Vec::new(),
        warm: world.warm_lines(&p.id),
        stages: flow
            .stages
            .iter()
            .map(|stage| ProjectStage {
                column: stage.column,
                after: stage.after.clone(),
                name: stage.name.clone(),
                kind: stage.kind.into(),
                color: stage.color.clone(),
            })
            .collect(),
    }
}

fn group(g: &model::Group) -> Group {
    Group {
        id: g.id.clone(),
        name: g.name.clone(),
        projects: g.projects.clone(),
        milestones: g.milestones.clone(),
        refining_at_once: g.refining_at_once,
        leaving: g.leaving,
        does: g.does.iter().map(|s| s.name().to_string()).collect(),
    }
}

/// The view of one issue, including closed issues.
pub fn issue_view(world: &World, i: &model::Issue) -> Issue {
    issue(
        world,
        i,
        &world.issue_flow(&i.id),
        world.work_health().remove(&i.id),
    )
}

fn issue(
    world: &World,
    i: &model::Issue,
    flow: &Flow,
    work_health: Option<crate::work_health::WorkHealth>,
) -> Issue {
    let (stage, stage_text) = text::stage_line(world, i, flow);
    let place = flow.place(i);
    let column = match i.stage {
        Stage::New => flow.stages.first(),
        _ => place
            .as_ref()
            .and_then(|p| flow.stages.iter().find(|s| s.name == p.stage)),
    }
    .map(|s| s.name.clone());
    let agents: Vec<_> = world
        .agents
        .values()
        .filter(|a| a.issue.as_ref() == Some(&i.id))
        .collect();
    let live: Vec<_> = agents
        .iter()
        .copied()
        .filter(|a| {
            a.works_on(&i.id)
                && !world.before_move(a)
                && world.person_stopped(&a.id).is_none()
                && world.agent_is_active_for_stage(a, i)
        })
        .collect();
    let (status, close_kind) = status_of(world, i, &live);
    let waits = world.wait_reasons(i, flow);
    let (open_blockers, dependency_chain) = world.dependencies(i);
    let (moves, move_lanes) = world.move_names(i, flow);
    Issue {
        summary: world
            .summaries
            .history
            .get(&i.id)
            .and_then(|h| h.latest.as_ref())
            .map(|s| s.line.clone()),
        summary_detail: world
            .summaries
            .history
            .get(&i.id)
            .and_then(|h| h.latest.clone()),
        version: world.updated.revision(&i.id),
        work_health,
        choices: world.role_choices(&i.id),
        offers: world.runtime_offers(),
        id: i.id.to_string(),
        title: i.title.clone(),
        stage,
        column,
        status,
        close_kind,
        stages: stage_rows(world, i, flow, place.as_ref(), &agents, &live),
        editor: None,
        loop_word: i.stage.into(),
        stage_text,
        milestone: i.milestone.clone(),
        group: i.group.clone(),
        depends_on: i.depends_on.iter().map(ToString::to_string).collect(),
        round: i.round,
        pulls: world
            .pulls_of(i)
            .into_iter()
            .map(|(repo, number)| Pull {
                repo: repo.clone(),
                number: number.clone(),
                merged: i.merged.contains(repo),
                url: world
                    .person_to_merge(i)
                    .filter(|(next, ..)| next == repo)
                    .and_then(|(.., url)| url),
            })
            .collect(),
        review_ok: i.review_ok,
        checks_ok: i.checks_ok,
        agents: agents.iter().map(|a| a.id.clone()).collect(),
        updated_ms: world.updated.at(&i.id),
        moves,
        move_lanes,
        skipped: i
            .flow
            .as_ref()
            .map(|f| f.skipped.clone())
            .unwrap_or_default(),
        assignable: world.assignable(&i.id),
        checks: i
            .plan
            .iter()
            .flat_map(|p| &p.checks)
            .map(|c| Check {
                done_when: without_paths(world, &c.done_when),
                proven_by: without_paths(world, &c.proven_by),
                state: c.state,
            })
            .collect(),
        person_checks: i
            .person_checks
            .iter()
            .map(|c| PersonCheck {
                done_when: without_paths(world, &c.done_when),
                proven_by: without_paths(world, &c.proven_by),
            })
            .collect(),
        reviews: i
            .reviews
            .iter()
            .map(|r| Review {
                round: r.round,
                reviewer: r.reviewer.clone(),
                verdict: if r.approve {
                    VerdictWord::Approve
                } else {
                    VerdictWord::Block
                },
                points: r
                    .points
                    .iter()
                    .enumerate()
                    .map(|(n, text)| ReviewPoint {
                        text: without_paths(world, text),
                        reply: r.replies.get(n).map(|reply| without_paths(world, reply)),
                        state: r.states.get(n).copied(),
                    })
                    .collect(),
            })
            .collect(),
        stopped: world.stopped_by(&i.id).cloned(),
        stopped_since: world
            .stopped_by(&i.id)
            .and_then(|a| world.person_stopped(a))
            .flatten(),
        waits,
        workflow_stop: flow.control.until().map(str::to_owned),
        workflow_stop_state: world.stop_state(i, flow),
        open_blockers,
        dependency_chain,
        steps: world.recent_steps(&i.id, None, false),
        notes: world
            .notes_on(&i.id)
            .into_iter()
            .map(NoteLine::of)
            .collect(),
        used: crate::used::by_role(world, &i.id),
        messages: i.plain_messages().map(MessageLine::of).collect(),
        peer_questions: i
            .peer_page(None)
            .take(crate::tell::PAGE)
            .map(|(n, q)| PeerQuestionLine {
                n: n as u32,
                question: MessageLine::of(&i.messages[q.question]),
                answer: q.answer.map(|pos| MessageLine::of(&i.messages[pos])),
                closed: q.closed.clone(),
            })
            .collect(),
    }
}

fn status_of(
    world: &World,
    i: &model::Issue,
    live: &[&model::Agent],
) -> (StatusWord, Option<CloseKind>) {
    use StatusWord::*;
    if i.stage == Stage::Done {
        let kind = if i.has_merged {
            CloseKind::Merged
        } else if i.closed_by_loop && i.selection.closing.is_some() {
            CloseKind::ClosedWithFinding
        } else if i.closed_by_loop {
            CloseKind::Merged
        } else {
            CloseKind::ClosedByPerson
        };
        return (Done, Some(kind));
    }
    let blocked = world.stopped_by(&i.id).is_some()
        || !i.main_red.is_empty()
        || world.person_to_merge(i).is_some()
        || i.unsure_close();
    let status = if live
        .iter()
        .any(|a| matches!(a.state, AgentState::Working { .. }))
        || (i.stage == Stage::Merging && !blocked && !world.awaits_close(i))
    {
        Busy
    } else if blocked
        || live.iter().any(|a| {
            matches!(
                a.state,
                AgentState::Blocked { .. } | AgentState::Errored { .. }
            )
        })
        || i.depends_on.iter().any(|id| !world.done(Some(id)))
    {
        Blocked
    } else if live.iter().any(|a| a.state == AgentState::Idle) {
        Busy
    } else if i.stage == Stage::New {
        New
    } else {
        Waiting
    };
    (status, None)
}

pub(crate) fn stage_rows(
    world: &World,
    i: &model::Issue,
    flow: &Flow,
    place: Option<&Place>,
    agents: &[&model::Agent],
    live: &[&model::Agent],
) -> Vec<StageRow> {
    let extra = world.repository_stages(i, flow);
    let stages = flow.stages.iter().chain(&extra);
    let at = place.and_then(|p| stages.clone().position(|s| s.name == p.stage));
    let refine = flow.stage_of(Step::Refine);
    let author = flow.stage_of(Step::Author);
    let review = flow.stage_of(Step::Review);
    let merge = flow.merge_stage();
    let role = match i.stage {
        Stage::Refining => Some(Role::Refiner),
        Stage::Ready | Stage::Working | Stage::Fixing { .. } => Some(Role::Author),
        Stage::InReview { .. } => Some(Role::Reviewer),
        Stage::Arbitration { .. } => Some(Role::Arbiter),
        _ => None,
    };
    let sent_back = i
        .flow
        .as_ref()
        .and_then(|state| state.revised_by.as_deref())
        .or_else(|| {
            match i.stage {
                Stage::Fixing { .. } if i.review_ok => merge,
                Stage::Fixing { .. } => review,
                _ => None,
            }
            .map(|stage| stage.name.as_str())
        });
    stages
        .enumerate()
        .map(|(n, stage)| {
            let review_state = i.review_for(Some(&stage.name));
            let active = at == Some(n) || (review_state.is_some() && i.accepts_reviews());
            let done = i.stage == Stage::Done
                || i.flow.as_ref().map_or_else(
                    || at.is_some_and(|at| n < at),
                    |f| {
                        f.completed.contains(&stage.name)
                            || (i.stage == Stage::Merging && at.is_some_and(|at| n < at))
                    },
                );
            let role = review_state
                .map(|r| {
                    if r.arbitrating {
                        Role::Arbiter
                    } else {
                        Role::Reviewer
                    }
                })
                .or(role);
            let agent = live
                .iter()
                .copied()
                .filter(|a| {
                    active
                        && Some(a.role) == role
                        && (review_state.is_none() || a.stage.as_ref() == Some(&stage.name))
                })
                .max_by_key(|a| {
                    (
                        matches!(a.state, AgentState::Working { .. }),
                        a.assigned_at.unwrap_or(a.started),
                    )
                });
            let (state, look) = if active && i.move_wait().is_some() {
                (StageRowState::Waiting, StageLook::Waiting)
            } else if active {
                stage_state(world, i, agent)
            } else if i
                .flow
                .as_ref()
                .is_some_and(|f| f.skipped_current(&stage.name))
            {
                (StageRowState::Skipped, StageLook::Done)
            } else if done {
                (StageRowState::Done, StageLook::Done)
            } else if stage.after.is_empty() && i.stage == Stage::New {
                (StageRowState::Next, StageLook::Next)
            } else {
                (StageRowState::Waiting, StageLook::Waiting)
            };
            let round = if let Some(selected) = i.selection.get(&stage.name) {
                selected.round
            } else if let Some(p) = place.filter(|p| p.stage == stage.name) {
                p.round
            } else if Some(stage) == merge && i.has_merged {
                1
            } else if let Some(state) = &i.flow {
                state
                    .stage_rounds
                    .get(&stage.name)
                    .copied()
                    .unwrap_or_default()
            } else if Some(stage) == review {
                i.round
            } else if Some(stage) == refine {
                u8::from(
                    i.plan.is_some()
                        || agents
                            .iter()
                            .any(|a| a.discussion.is_none() && a.role == Role::Refiner),
                )
            } else if Some(stage) == author && done {
                i.round.max(u8::from(
                    i.has_merged
                        || agents
                            .iter()
                            .any(|a| a.discussion.is_none() && a.role == Role::Author),
                ))
            } else {
                0
            };
            let start_refusal = world.stage_start(i, flow, stage).err();
            StageRow {
                can_start: start_refusal.is_none(),
                start_refusal,
                column: stage.column,
                after: stage.after.clone(),
                stage: stage.name.clone(),
                state,
                look,
                history: [
                    (refine, StageWord::Refining),
                    (author, StageWord::Working),
                    (review, StageWord::InReview),
                    (merge, StageWord::Merging),
                ]
                .into_iter()
                .find_map(|(s, word)| (s == Some(stage)).then_some(word)),
                round,
                agent: agent.map(|a| a.id.clone()),
                runtime: agent.and_then(|a| a.runtime.clone()),
                model: agent.and_then(|a| a.model.clone()),
                sent_back_from: sent_back.filter(|_| at == Some(n)).map(str::to_owned),
                color: stage.color.clone(),
            }
        })
        .collect()
}

fn stage_state(
    world: &World,
    i: &model::Issue,
    agent: Option<&model::Agent>,
) -> (StageRowState, StageLook) {
    use StageRowState as State;
    if world.stopped_by(&i.id).is_some() {
        return (State::Stopped, StageLook::NeedsPerson);
    }
    if !i.main_red.is_empty() || world.person_to_merge(i).is_some() || i.unsure_close() {
        return (State::NeedsPerson, StageLook::NeedsPerson);
    }
    match agent.map(|a| &a.state) {
        Some(AgentState::Blocked { .. }) => (State::Blocked, StageLook::NeedsPerson),
        Some(AgentState::Errored { .. }) => (State::Errored, StageLook::NeedsPerson),
        Some(AgentState::Working { .. }) => (State::Working, StageLook::Working),
        Some(AgentState::Idle) => (State::Idle, StageLook::Working),
        Some(AgentState::Unknown) => (State::Unknown, StageLook::Waiting),
        _ if i.stage == Stage::Merging => (State::Working, StageLook::Working),
        _ => (State::Next, StageLook::Next),
    }
}

fn agent(world: &World, a: &model::Agent, resume_reason: Option<String>) -> Agent {
    Agent {
        terminal: world.terminals.get(&a.id).cloned(),
        may_resume: resume_reason.is_none(),
        resume_reason,
        refusals: a.refusals,
        id: a.id.clone(),
        group: a.group.clone(),
        role: a.role.name().into(),
        issue: a.issue.as_ref().map(ToString::to_string),
        machine: a.machine.clone(),
        folder: a.folder.clone(),
        state: (&a.state).into(),
        state_text: without_paths(world, &text::agent_state(&a.state)),
        started: a.started,
        started_ms: world.activity.started_ms(&a.id),
        effort: a.effort.clone(),
        runtime: a.runtime.clone(),
        model: a.model.clone(),
        resumed_from: a.resumed_from.clone(),
        account: a.account.as_ref().map(|x| x.name.clone()),
        stopped_by_person: world.person_stopped(&a.id).is_some(),
        stopped_at: world.person_stopped(&a.id).flatten(),
        assigned: a.assigned(),
        unassigned: a.unassigned && a.state != AgentState::Ended,
        activity: activity(world, &a.state),
        state_since_ms: world.activity.since_ms(&a.id),
        recent: world.activity.series(&a.id),
        context: world.readings.get(&a.id).map(|r| Context {
            tokens: r.context_tokens,
            window: r.context_window,
        }),
        usage: world.readings.get(&a.id).map(|r| Usage {
            tokens: r.total_tokens,
            cost_cents: r.cost_cents,
        }),
    }
}

/// An agent's own line on what it is doing, for its state, without work
/// folders' paths; none for an idle or ended agent, or an empty line.
fn activity(world: &World, state: &AgentState) -> Option<String> {
    let line = match state {
        AgentState::Working { doing } => doing,
        AgentState::Blocked { reason } => reason,
        AgentState::Errored { line, .. } => line,
        AgentState::Idle | AgentState::Ended | AgentState::Unknown => return None,
    };
    let line = line.trim();
    (!line.is_empty()).then(|| without_paths(world, line))
}

fn decision(world: &World, d: &model::Decision) -> Decision {
    Decision {
        id: d.id.0,
        issue: d.issue.to_string(),
        by: d.by.clone(),
        question: d.question.clone(),
        options: d.options.clone(),
        chosen: d.chosen + 1,
        reason: d.reason.clone(),
        overturned_to: d
            .overturned_to
            .filter(|o| *o < d.options.len())
            .map(|o| o + 1),
        overturn_reason: d.overturn_reason.clone(),
        cost: d.cost,
        point: d.point.map(|at| DecisionPoint {
            at,
            passed: world.issues.get(&d.issue).is_some_and(|i| at.passed(i)),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;
    use crate::event::Event;
    use crate::event::Verdict;
    use crate::host::Host;
    use crate::ids::{DecisionId, IssueId};
    use crate::model::{Addresses, DecisionKind, Plan, Role};
    use crate::sender::Digest;
    use crate::settings::{Scope, Value};

    #[test]
    fn group_and_machine_rows_explain_stage_coverage_and_capacity() {
        a_group_shows_the_stages_it_does_and_an_issue_why_no_group_moves_it_on();
        machines_show_the_slots_their_holders_and_when_each_disk_answered();
    }

    fn a_group_shows_the_stages_it_does_and_an_issue_why_no_group_moves_it_on() {
        let mut w = crate::text::stages::split();
        let mut outside = synced("rota", "31", "Light lamp 31", vec![]);
        if let Event::IssueSynced {
            from_outside,
            milestone,
            ..
        } = &mut outside
        {
            *from_outside = true;
            *milestone = Some(MilestoneId::new("Next"));
        }
        w.apply(&outside);
        let view = View::new(&w, &BTreeMap::new());
        let does: Vec<(&str, Vec<&str>)> = view
            .groups
            .iter()
            .map(|g| (g.id.0.as_str(), g.does.iter().map(String::as_str).collect()))
            .collect();
        assert_eq!(
            does,
            [
                ("makers", vec!["author"]),
                ("planning", vec!["refine"]),
                ("research", vec!["investigate"]),
            ]
        );
        let waits = |key: &str| {
            view.issues
                .iter()
                .find(|i| i.id == key)
                .and_then(|i| i.waits.first().map(|wait| wait.words.clone()))
        };
        assert_eq!(
            waits("rota#12").as_deref(),
            Some("no group reviews rota's Next issues")
        );
        assert_eq!(
            waits("rota#20").as_deref(),
            Some("no group refines rota's Later issues")
        );
        assert_eq!(waits("rota#30"), None, "planning refines it");
        let why = "a person to take in this outside issue with temet-work refine rota#31 --send";
        assert_eq!(waits("rota#31").as_deref(), Some(why));
        let outside = view
            .issues
            .iter()
            .find(|i| i.id == "rota#31")
            .expect("outside issue");
        assert_eq!(outside.waits[0].kind, WaitKind::PersonIntake);
        let status = crate::text::text(&w, &BTreeMap::new());
        assert!(
            status.contains(&format!("rota#31 waits: {why}")),
            "{status}"
        );
        let shown = crate::text::issue(&w, &IssueId::new("rota", "31"), &Err("unread".into()))
            .expect("known issue");
        assert!(shown.contains(&format!("Waits: {why}")), "{shown}");
        let mut json = serde_json::to_value(&view).expect("serializes");
        for g in json["groups"].as_array_mut().expect("groups") {
            g.as_object_mut().expect("a group").remove("does");
        }
        for i in json["issues"].as_array_mut().expect("issues") {
            i.as_object_mut().expect("an issue").remove("waits");
        }
        let older: View = serde_json::from_value(json).expect("parses");
        assert!(older.groups.iter().all(|g| g.does.is_empty()));
        assert!(older.issues.iter().all(|i| i.waits.is_empty()));
    }
    /// When another agent's last turn ended on a usage limit.
    const LIMITED_MS: u64 = 1_795_700_000_456;
    /// The runtime the test's agents run, and the model most of them were
    /// started with.
    const RUNTIME: &str = "hex";
    const MODEL: &str = "anthill";

    /// The time of a test's `n`th event: one a minute.
    fn minute(n: usize) -> u64 {
        1_795_000_000_000 + 60_000 * n as u64
    }

    fn added(project: &str, tracker: &str, name: &str) -> Event {
        Event::ProjectAdded {
            project: ProjectId::new(project),
            tracker: tracker.into(),
            name: name.into(),
            code_host: None,
            repo: None,
        }
    }

    fn synced(project: &str, key: &str, title: &str, depends_on: Vec<IssueId>) -> Event {
        Event::IssueSynced {
            labels: None,
            issue: IssueId::new(project, key),
            title: title.into(),
            milestone: Some(MilestoneId::new("The Clacks")),
            depends_on,
            order: key.parse().unwrap_or_default(),
            from_outside: false,
            closed: false,
        }
    }

    /// The secret digest of the `n`th agent.
    fn digest(n: u8) -> Digest {
        Digest::from_bytes(&[0xd0 + n; 32])
    }

    /// An agent: its id, role, the key of its issue in `watch`, its state, and
    /// the runtime and model it was started with.
    type Started = (
        &'static str,
        Role,
        &'static str,
        AgentState,
        Option<&'static str>,
        Option<&'static str>,
    );

    /// The agents. The refiner's settings named no model; the ended author is
    /// from a log older than runtimes on its start.
    fn agents() -> [Started; 5] {
        [
            (
                "refiner-1",
                Role::Refiner,
                "2",
                AgentState::Idle,
                Some(RUNTIME),
                None,
            ),
            (
                "author-2",
                Role::Author,
                "3",
                AgentState::Working {
                    doing: "winding the clock".into(),
                },
                Some(RUNTIME),
                Some(MODEL),
            ),
            (
                "reviewer-3",
                Role::Reviewer,
                "4",
                AgentState::Blocked {
                    reason: "permission".into(),
                },
                Some(RUNTIME),
                Some(MODEL),
            ),
            (
                "author-4",
                Role::Author,
                "5",
                AgentState::Errored {
                    line: "usage limit reached".into(),
                    limit: true,
                },
                Some(RUNTIME),
                Some(MODEL),
            ),
            ("author-5", Role::Author, "6", AgentState::Ended, None, None),
        ]
    }

    /// An arbiter's ruling on `watch#key`, with the cost and point a ruling
    /// records.
    fn ruled(id: u64, key: &str, approve: bool) -> Event {
        let (cost, point) = model::Decision::ruling_cost(approve);
        Event::DecisionMade {
            decision: model::Decision {
                id: DecisionId(id),
                issue: IssueId::new("watch", key),
                by: AgentId::new("arbiter-6"),
                kind: DecisionKind::Ruling { approve },
                question: format!("Does watch#{key} merge after 3 review rounds?"),
                options: vec!["merge".into(), "fix first".into()],
                chosen: usize::from(!approve),
                reason: "the bells were rung by the book".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: Some(cost),
                point: Some(point),
            },
        }
    }

    fn listed(project: &str, milestone: &str, due: Option<&str>) -> Event {
        Event::MilestoneSynced {
            project: ProjectId::new(project),
            milestone: MilestoneId::new(milestone),
            due: due.map(String::from),
            number: None,
            open: true,
        }
    }

    fn decided(id: u64, key: &str, by: &str, options: &[&str], chosen: usize) -> Event {
        Event::DecisionMade {
            decision: model::Decision {
                id: DecisionId(id),
                issue: IssueId::new("watch", key),
                by: AgentId::new(by),
                kind: DecisionKind::Choice,
                question: format!("How is watch#{key} to be done?"),
                options: options.iter().map(ToString::to_string).collect(),
                chosen,
                reason: "it is easier to undo".into(),
                overturned_to: None,
                overturn_reason: String::new(),
                outcome: None,
                ran_as: None,
                cost: Some(Cost::Low),
                point: Some(Point::Merge),
            },
        }
    }

    /// An area `ankh-morpork` holding `watch`, a project `unseen` outside it, a
    /// group, issues in most stages and agents in every state, each event a
    /// minute after the one before, and two open milestones on `watch`.
    fn world() -> World {
        let watch = |key: &str| IssueId::new("watch", key);
        let mut events = vec![
            added("watch", "fake", "ankh-morpork/watch"),
            added("unseen", "fake", "unseen/university"),
            Event::AreaDefined {
                area: ProjectId::new("ankh-morpork"),
                name: "Ankh-Morpork".into(),
                projects: vec![ProjectId::new("watch")],
                tracker: "fake".into(),
                tracker_name: "AM".into(),
            },
            Event::FolderAdded {
                folder: FolderId::new("yard-1"),
                project: ProjectId::new("watch"),
                machine: MachineId::new("pseudopolis"),
                path: FOLDER_PATH.into(),
                kind: Default::default(),
            },
            listed("watch", "The Clacks", Some("2026-12-12")),
            listed("watch", "Snuff", None),
            Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "investigate".into(),
                value: Value::Text("make ring-the-bells".into()),
                by: "person".into(),
            },
            Event::GroupCreated {
                group: GroupId::new("night-watch"),
                name: "Night Watch".into(),
                projects: vec![ProjectId::new("watch"), ProjectId::new("unseen")],
                areas: Vec::new(),
                milestones: vec![MilestoneId::new("The Clacks")],
                refining_at_once: 2,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            synced("watch", "1", "Count the spoons", vec![]),
            synced("watch", "2", "Light the lamps", vec![]),
            synced("watch", "3", "Wind the clock", vec![]),
            synced("watch", "4", "Ring the bells", vec![]),
            synced("watch", "5", "Sweep the yard", vec![]),
            synced("watch", "6", "Feed the swamp dragon", vec![]),
            synced("watch", "7", "Oil the gate", vec![]),
            synced("unseen", "1", "Catalogue the library", vec![watch("3")]),
        ];
        for (n, (agent, role, key, state, runtime, model)) in (1..).zip(agents()) {
            events.push(Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new(agent),
                group: GroupId::new("night-watch"),
                role,
                issue: Some(watch(key)),
                machine: MachineId::new("pseudopolis"),
                folder: (role == Role::Author).then(|| FolderId::new("yard-1")),
                fresh: None,
                secret_digest: Some(digest(n)),
                runtime: runtime.map(String::from),
                model: model.map(String::from),
                session_id: None,
            });
            events.push(Event::AgentChanged {
                agent: AgentId::new(agent),
                state,
                lost: false,
            });
        }
        events.extend([
            decided(
                1,
                "3",
                "author-2",
                &["wind it nightly", "wind it weekly"],
                0,
            ),
            decided(2, "4", "reviewer-3", &["one bell", "two", "all of them"], 1),
            Event::DecisionOverturned {
                decision: DecisionId(2),
                to: 2,
                reason: "the guild pays by the bell".into(),
                by: "person".into(),
            },
            ruled(3, "4", true),
            ruled(4, "6", false),
            Event::AgentStoppedByPerson {
                agent: AgentId::new("refiner-1"),
            },
            Event::AgentChanged {
                agent: AgentId::new("author-2"),
                state: AgentState::Idle,
                lost: false,
            },
            Event::AgentChanged {
                agent: AgentId::new("author-2"),
                state: AgentState::Working {
                    doing: "oiling the escapement".into(),
                },
                lost: false,
            },
            Event::AgentChanged {
                agent: AgentId::new("author-2"),
                state: AgentState::Working {
                    doing: "winding the clock".into(),
                },
                lost: false,
            },
        ]);
        let (mut w, _) =
            World::default().replay_at(events.iter().enumerate().map(|(n, e)| (minute(n), e)));
        let id = watch("12");
        let now = minute(events.len() - 1);
        w.apply_at(
            now,
            &synced("watch", "12", "Check the signal shutters", vec![]),
        );
        w.issues.get_mut(&id).unwrap().stage = Stage::Refining;
        w.apply_at(
            now,
            &Event::PlanWritten {
                issue: id.clone(),
                plan: Plan::default(),
            },
        );
        let reviewing = w.issues.get_mut(&id).expect("synced");
        reviewing.stage = Stage::InReview { round: 1 };
        reviewing.round = 1;
        reviewing.group = Some(GroupId::new("night-watch"));
        w.apply_at(
            now,
            &Event::ReviewFinished {
                issue: id.clone(),
                round: 1,
                verdict: Verdict::Block {
                    points: vec!["Check the shutters at dusk".into()],
                },
                failed: None,
                open: None,
                size: None,
                opened: None,
                took_ms: None,
            },
        );
        w.apply_at(
            now,
            &Event::AgentStarted {
                agent: AgentId::new("author-6"),
                group: GroupId::new("night-watch"),
                role: Role::Author,
                issue: Some(id),
                machine: MachineId::new("pseudopolis"),
                folder: None,
                fresh: None,
                secret_digest: Some(digest(6)),
                runtime: Some(RUNTIME.into()),
                model: Some(MODEL.into()),
                session_id: None,
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
            },
        );
        change_at(&mut w, now, "author-6", working("checking the shutters"));
        let mut at = |id: IssueId, stage: Stage, round: u8| {
            let i = w.issues.get_mut(&id).expect("synced");
            i.stage = stage;
            i.round = round;
            i.group = (stage != Stage::New).then(|| GroupId::new("night-watch"));
        };
        at(watch("1"), Stage::New, 0);
        at(watch("2"), Stage::Refining, 0);
        at(watch("3"), Stage::Working, 0);
        at(watch("4"), Stage::InReview { round: 3 }, 3);
        at(watch("5"), Stage::Fixing { round: 1 }, 1);
        at(watch("6"), Stage::Done, 1);
        at(watch("7"), Stage::Done, 0);
        at(IssueId::new("unseen", "1"), Stage::Ready, 0);
        w.issues.get_mut(&watch("3")).expect("synced").person_checks = vec![
            model::Check::new(
                "the clock keeps time through the night",
                "comparing it with the Patrician's at dawn",
            ),
            model::Check::new("the key hangs by the door", ""),
        ];
        let check = |done_when: &str, proven_by: &str, state| model::Check {
            state: Some(state),
            ..model::Check::new(done_when, proven_by)
        };
        let checks = [
            (
                "4",
                vec![check(
                    "the clock strikes thirteen",
                    "listening at midnight",
                    CheckState::Running,
                )],
            ),
            (
                "5",
                vec![
                    check(
                        "the cobbles are clear",
                        "walking the yard at dawn",
                        CheckState::Passed,
                    ),
                    check("the drains run", "pouring a bucket", CheckState::Running),
                    check(
                        "the leaves are bagged",
                        "counting the bags",
                        CheckState::Waiting,
                    ),
                    check(
                        "the corner smells of nothing",
                        "sniffing the corner",
                        CheckState::Failed,
                    ),
                ],
            ),
        ];
        for ((key, checks), number) in checks.into_iter().zip(["41", "52"]) {
            let i = w.issues.get_mut(&watch(key)).expect("synced");
            i.pulls.insert(ProjectId::new("watch"), number.into());
            i.plan = Some(Plan {
                checks,
                settings: [("model".to_string(), Value::Text("the-luggage".into()))].into(),
                ..Plan::default()
            });
        }
        let reviewed = w.issues.get_mut(&watch("4")).expect("synced");
        reviewed.review_ok = true;
        reviewed.checks_ok = Some(false);
        reviewed.reviews = vec![
            model::Review {
                size: None,
                opened: None,
                took_ms: None,
                round: 1,
                reviewer: Some(AgentId::new("reviewer-3")),
                approve: false,
                points: vec!["the bell is cracked".into(), "the rope is frayed".into()],
                replies: vec![
                    "recast the bell".into(),
                    "the rope stays: it was checked".into(),
                ],
                states: vec![PointState::Resolved, PointState::Open],
                outcome: None,
                ran_as: None,
                tests: None,
                heads: Default::default(),
            },
            model::Review {
                size: None,
                opened: None,
                took_ms: None,
                round: 2,
                reviewer: Some(AgentId::new("reviewer-3")),
                approve: false,
                points: vec!["the rope is frayed".into()],
                replies: vec!["a new rope is on order".into()],
                states: vec![PointState::Open],
                outcome: None,
                ran_as: None,
                tests: None,
                heads: Default::default(),
            },
        ];
        let address = |issues: Option<&str>, code: Option<&str>| Addresses {
            issues: issues.map(String::from),
            code: code.map(String::from),
            ..Default::default()
        };
        w.addresses = [
            (
                ProjectId::new("watch"),
                address(
                    Some("https://tracker.example.com/ankh-morpork/watch/issues"),
                    Some("https://git.example.com/ankh-morpork/watch"),
                ),
            ),
            (
                ProjectId::new("ankh-morpork"),
                address(Some("https://tracker.example.com/browse/AM"), None),
            ),
        ]
        .into();
        let fixing = w.issues.get_mut(&watch("5")).expect("synced");
        fixing.fix = vec!["the broom is missing".into()];
        w.issues.get_mut(&watch("5")).expect("synced").milestone = None;
        w.agents
            .get_mut(&AgentId::new("author-2"))
            .expect("started")
            .limited_ms = Some(LIMITED_MS);
        let reading = |context_tokens, context_window, total_tokens, cost_cents| model::Reading {
            context_tokens,
            context_window,
            total_tokens,
            cost_cents,
            requests: None,
        };
        w.readings = [
            (
                AgentId::new("author-2"),
                reading(84_000, Some(200_000), 1_250_000, None),
            ),
            (
                AgentId::new("reviewer-3"),
                reading(20_500, None, 41_000, None),
            ),
            (
                AgentId::new("author-4"),
                reading(176_000, Some(258_400), 2_900_000, Some(1_234)),
            ),
        ]
        .into();
        w
    }

    fn problems() -> BTreeMap<String, String> {
        [("tracker".to_string(), "the clacks are down".to_string())].into()
    }

    const SNAPSHOT: &str = include_str!("../tests/fixtures/view.json");

    fn machines_show_the_slots_their_holders_and_when_each_disk_answered() {
        let mut w = World::default();
        w.clock.now_ms = 600_000;
        let ankh = MachineId::new("ankh");
        let morpork = MachineId::new("morpork");
        for (machine, slots, read_ms) in [(&ankh, 4, 595_000), (&morpork, 2, 300_000)] {
            w.slots.insert(
                machine.clone(),
                crate::machine::Limits {
                    sessions: Some(slots),
                    commands: Some(1),
                    accept: Some(vec![ProjectId::new("watch")]),
                    ..Default::default()
                },
            );
            w.disk_limits.insert(machine.clone(), 8);
            w.disk_free.insert(
                machine.clone(),
                model::DiskReading {
                    read_ms,
                    free_bytes: 12 * crate::disk::GB,
                },
            );
        }
        for key in ["12", "14"] {
            let id = IssueId::new("ankh-morpork/watch", key);
            w.active_slots.insert(crate::capacity::Slot {
                machine: ankh.clone(),
                owner: crate::Stream::Issue(id.clone()),
                command: false,
                job: id.to_string(),
            });
        }
        w.active_slots.insert(crate::capacity::Slot {
            machine: ankh.clone(),
            owner: crate::Stream::Project(ProjectId::new("watch")),
            command: true,
            job: "after merge of watch".into(),
        });
        let view = View::new(&w, &BTreeMap::new());
        let line = |name: MachineId| view.machines.iter().find(|m| m.name == name).unwrap();
        let a = line(ankh);
        assert_eq!(a.slots, Some(4));
        assert_eq!(a.commands, Some(1));
        assert_eq!(a.command_holders, ["after merge of watch"]);
        assert_eq!(a.accept, Some(vec!["watch".to_string()]));
        assert_eq!(
            a.holders,
            ["ankh-morpork/watch#12", "ankh-morpork/watch#14"]
        );
        assert!(a.reached);
        assert_eq!(a.answered_ms, Some(595_000));
        let m = line(morpork);
        assert!(!m.reached);
        assert!(m.holders.is_empty());
        assert_eq!(m.slots, Some(2));
        assert_eq!(m.answered_ms, Some(300_000));
        for machine in [a, m] {
            assert_eq!(machine.disk_limit_gb, Some(8));
            assert_eq!(machine.disk_free_bytes, Some(12 * crate::disk::GB));
        }
    }

    #[test]
    fn the_json_snapshot_counts_outcomes_and_omits_private_fields() {
        the_view_as_json_is_the_snapshot_and_counts_outcomes_per_role_and_agent();
        the_json_holds_no_digest_path_fix_or_setting();
    }

    fn the_view_as_json_is_the_snapshot_and_counts_outcomes_per_role_and_agent() {
        {
            let mut w = world();
            w.summaries
                .history
                .entry(IssueId::new("watch", "12"))
                .or_default()
                .latest = Some(crate::summary::example());
            let mut scheduled = w.clone();
            scheduled.apply(&Event::PersonalSchedulesSet {
                definitions: crate::schedule::personal(
                    &"[[schedule]]\nproject='watch'\nname='bells'\nevery='day'\nat='06:30'\nrun='ring'"
                        .parse()
                        .expect("a schedule"),
                )
                .expect("a schedule"),
            });
            for event in scheduled.configure_schedules(0) {
                scheduled.apply(&event);
            }
            w.schedule_plans = scheduled.schedule_plans;
            w.schedule_queues = scheduled.schedule_queues;
            w.settings.insert(
                (
                    crate::settings::Scope::Project(ProjectId::new("watch")),
                    None,
                    crate::warm::WARM.into(),
                ),
                crate::settings::Entry {
                    value: crate::settings::Value::Flag(true),
                    by: "person".into(),
                },
            );
            let session = crate::warm::Session {
                spec: crate::warm::Spec {
                    project: ProjectId::new("watch"),
                    stage: "plan".into(),
                    machine: MachineId::new("pseudopolis"),
                    runtime: "hex".into(),
                    account: None,
                    model: None,
                    effort: None,
                    source: String::new(),
                },
                id: "0b1c".into(),
                runner: "clacks".into(),
                folder: "/srv/watch/readers".into(),
                started_ms: minute(0),
                terminal: None,
                phase: crate::warm::Phase::Ready,
            };
            w.warm.insert(
                session.spec.key(),
                crate::warm::Warm {
                    revision: 4,
                    asked: false,
                    session: Some(session),
                },
            );
            let view = View::new(&w, &problems());
            let [bells] = view.projects[1].schedules.as_slice() else {
                panic!("one schedule: {:?}", view.projects[1].schedules);
            };
            assert_eq!(bells.next_ms, Some(23_400_000));
            assert!(view.projects[0].schedules.is_empty());
            assert_eq!(view.accounts[0].waiting, 1);
            assert_eq!(view.accounts[0].next_continue_ms, Some(minute(38)));
            let json = serde_json::to_string_pretty(&view).expect("json") + "\n";
            let revised = view
                .issues
                .iter()
                .find(|i| i.id == "watch#12")
                .expect("a completed review");
            let health = revised.work_health.as_ref().expect("review history");
            assert_eq!(health.rounds["review"], 1);
            assert_eq!(json, SNAPSHOT);
            let yard = view
                .issues
                .iter()
                .find(|i| i.id == "watch#5")
                .expect("yard");
            assert_eq!(
                yard.waits.iter().map(|w| w.kind).collect::<Vec<_>>(),
                [WaitKind::NoGroup, WaitKind::OutOfScope]
            );
            assert_eq!(
                serde_json::from_str::<View>(&json).expect("a view"),
                view,
                "it reads back"
            );
        }
        {
            let count = |role, ran_as: Option<&str>, outcome, count| model::OutcomeCount {
                role,
                ran_as: ran_as.map(str::to_string),
                outcome,
                count,
            };
            let mut w = world();
            let none = BTreeMap::new();
            assert!(View::new(&w, &none).judged.outcomes.is_empty());
            assert!(
                !serde_json::to_string(&View::new(&w, &none))
                    .expect("json")
                    .contains("outcomes"),
                "a view with no counts has no outcomes key"
            );
            let ids: Vec<IssueId> = w.issues.keys().take(2).cloned().collect();
            assert_eq!(ids.len(), 2, "two issues");
            w.issues.get_mut(&ids[0]).expect("issue").stage = Stage::Done;
            w.issues.get_mut(&ids[0]).expect("issue").outcomes = vec![
                count(Role::Reviewer, Some("vimes"), model::Outcome::Merged, 2),
                count(Role::Reviewer, Some("vimes"), model::Outcome::BorneOut, 1),
                count(Role::Arbiter, Some("vetinari"), model::Outcome::Kept, 1),
            ];
            w.issues.get_mut(&ids[1]).expect("issue").outcomes = vec![
                count(Role::Reviewer, Some("carrot"), model::Outcome::Merged, 1),
                count(Role::Reviewer, Some("vimes"), model::Outcome::Merged, 1),
                count(Role::Arbiter, None, model::Outcome::Overturned, 1),
            ];
            let view = View::new(&w, &none);
            let shown: Vec<(&str, Option<&str>, model::Outcome, u64)> = view
                .judged
                .outcomes
                .iter()
                .map(|c| (c.role.as_str(), c.agent.as_deref(), c.outcome, c.count))
                .collect();
            assert_eq!(
                shown,
                [
                    ("reviewer", Some("carrot"), model::Outcome::Merged, 1),
                    ("reviewer", Some("vimes"), model::Outcome::Merged, 3),
                    ("reviewer", Some("vimes"), model::Outcome::BorneOut, 1),
                    ("arbiter", None, model::Outcome::Overturned, 1),
                    ("arbiter", Some("vetinari"), model::Outcome::Kept, 1),
                ]
            );
            let json = serde_json::to_value(&view).expect("json");
            assert_eq!(
                json["outcomes"][1],
                serde_json::json!({
                    "role": "reviewer", "agent": "vimes", "outcome": "merged", "count": 3
                })
            );
            assert_eq!(
                serde_json::from_value::<View>(json).expect("a view"),
                view,
                "it reads back"
            );
        }
    }

    #[test]
    fn issue_rows_show_stage_checks_rulings_and_review_points() {
        an_issues_status_word_and_flow_rows_follow_its_state();
        each_check_shows_its_state();
        a_ruling_and_a_recorded_choice_have_their_cost_and_their_point_at_the_merge();
        points_show_their_reply_and_state_and_an_older_log_gives_none();
    }

    fn an_issues_status_word_and_flow_rows_follow_its_state() {
        let mut w = world();
        let id = IssueId::new("watch", "12");
        let dep = IssueId::new("watch", "7");
        let project = id.project.clone();
        let author = AgentId::new("author-6");
        let show = |w: &World| issue_view(w, &w.issues[&id]);
        let issue = show(&w);
        assert_eq!(issue.status, StatusWord::Busy);
        assert!(
            !serde_json::to_value(&issue)
                .expect("issue")
                .as_object()
                .unwrap()
                .contains_key("close_kind")
        );
        let poses: Vec<_> = issue
            .stages
            .iter()
            .map(|row| (row.stage.as_str(), row.look, row.round))
            .collect();
        assert_eq!(
            poses,
            [
                ("plan", StageLook::Done, 1),
                ("plan-review", StageLook::Done, 0),
                ("implement", StageLook::Working, 2),
                ("review", StageLook::Waiting, 1),
                ("merge", StageLook::Waiting, 0),
            ]
        );
        assert!(issue.stages.iter().enumerate().all(|(n, s)| s.column == n));
        let row = &issue.stages[2];
        assert_eq!(row.sent_back_from.as_deref(), Some("review"));
        assert_eq!(row.agent.as_ref(), Some(&author));
        assert_eq!(row.runtime.as_deref(), Some(RUNTIME));
        assert_eq!(row.model.as_deref(), Some(MODEL));

        w.issues.get_mut(&dep).unwrap().stage = Stage::New;
        w.apply(&synced(
            "watch",
            "12",
            "Check the signal shutters",
            vec![dep.clone()],
        ));
        change_at(&mut w, minute(30), "author-6", AgentState::Idle);
        w.issues.get_mut(&id).unwrap().stage = Stage::Ready;
        assert_eq!(show(&w).status, StatusWord::Blocked, "waits on #7");
        w.issues.get_mut(&dep).unwrap().stage = Stage::Done;
        change_at(&mut w, minute(30), "author-6", AgentState::Ended);
        assert_eq!(show(&w).status, StatusWord::Waiting);
        w.issues.get_mut(&id).unwrap().stage = Stage::New;
        let new = show(&w);
        assert_eq!(new.status, StatusWord::New);
        assert_eq!(new.column.as_deref(), Some("plan"));
        assert_eq!(new.stages[0].look, StageLook::Next);

        let fixture = world();
        for (key, state) in [
            ("2", StageRowState::Stopped),
            ("4", StageRowState::Blocked),
            ("5", StageRowState::Errored),
        ] {
            let issue = issue_view(&fixture, &fixture.issues[&IssueId::new("watch", key)]);
            assert_eq!(issue.status, StatusWord::Blocked, "watch#{key}");
            assert!(
                issue
                    .stages
                    .iter()
                    .any(|row| row.state == state && row.look == StageLook::NeedsPerson),
                "watch#{key}"
            );
        }

        let mut closed = synced("watch", "7", "Oil the gate", vec![]);
        let Event::IssueSynced { closed: close, .. } = &mut closed else {
            unreachable!()
        };
        *close = true;
        w.issues.get_mut(&dep).unwrap().stage = Stage::New;
        w.apply(&closed);
        assert_eq!(
            issue_view(&w, &w.issues[&dep]).close_kind,
            Some(CloseKind::ClosedByPerson)
        );
        w.issues.get_mut(&id).unwrap().stage = Stage::Merging;
        w.apply(&Event::Merged {
            snapshot: None,
            issue: id.clone(),
            repo: None,
            commit: None,
        });
        let merged = show(&w);
        assert_eq!(
            (merged.status, merged.close_kind, merged.column),
            (StatusWord::Done, Some(CloseKind::Merged), None)
        );
        let mut json = serde_json::to_value(show(&w)).expect("issue");
        json["close_kind"] = "closed_with_finding".into();
        let finding: Issue = serde_json::from_value(json.clone()).expect("issue");
        assert_eq!(finding.close_kind, Some(CloseKind::ClosedWithFinding));
        assert_eq!(serde_json::to_value(finding).expect("issue"), json);

        w.apply(&Event::SettingSet {
            scope: Scope::Project(project.clone()),
            role: None,
            key: crate::flow::FLOW_SETTING.into(),
            value: Value::Text(
                r##"
[[stage]]
name = "survey"
color = "#2e8465"
[[stage]]
name = "build"
checkout = "worktree"
"##
                .into(),
            ),
            by: "person".into(),
        });
        w.issues.get_mut(&id).unwrap().stage = Stage::New;
        let view = View::new(&w, &BTreeMap::new());
        let stages = &view
            .projects
            .iter()
            .find(|p| p.id == project)
            .unwrap()
            .stages;
        assert_eq!(
            stages.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
            ["survey", "build"]
        );
        assert_eq!(stages[0].color.as_deref(), Some("#2e8465"));
        let issue = issue_of(&view, "watch#12");
        assert_eq!(issue.column.as_deref(), Some("survey"));
        assert_eq!(issue.stages[0].color, stages[0].color);
        w.apply(&Event::SettingSet {
            scope: Scope::Project(project.clone()),
            role: None,
            key: crate::flow::FLOW_SETTING.into(),
            value: Value::Text(crate::flow::tests::PARALLEL.into()),
            by: "person".into(),
        });
        let view = View::new(&w, &BTreeMap::new());
        let columns = &view
            .projects
            .iter()
            .find(|p| p.id == project)
            .unwrap()
            .stages;
        let rows = &issue_of(&view, "watch#12").stages;
        assert_eq!(
            rows.iter()
                .map(|r| (r.stage.as_str(), r.column))
                .collect::<Vec<_>>(),
            [
                ("plan", 0),
                ("implement", 1),
                ("security", 2),
                ("review", 2),
                ("merge", 3)
            ]
        );
        assert_eq!(rows[2].after, ["implement"]);
        assert_eq!(rows[2].after, rows[3].after);
        assert_eq!(rows[4].after, ["security", "review"]);
        assert_eq!(columns.len(), rows.len());
        assert!(
            columns
                .iter()
                .zip(rows)
                .all(|(p, r)| p.column == r.column && p.after == r.after)
        );
    }

    /// A host over the snapshot world after one batch, whose problems include a
    /// line for the blocked reviewer naming its readers' folder and one for the
    /// errored author naming its work folder's path.
    fn ticked() -> Host {
        let world = World {
            readers: Some(READERS_PATH.into()),
            ..world()
        };
        let mut host = Host::new(world, Vec::new());
        host.advance(0).expect("advance");
        host
    }

    const FOLDER_PATH: &str = "/srv/pseudopolis-yard/watch";

    const READERS_PATH: &str = "/srv/pseudopolis-yard/readers";

    fn the_json_holds_no_digest_path_fix_or_setting() {
        let host = ticked();
        for (key, path) in [
            ("blocked: reviewer-3", READERS_PATH),
            ("errored: author-4", FOLDER_PATH),
        ] {
            let line = &host.problems()[key];
            assert!(line.contains(path), "the host names it: {line}");
        }
        let w = host.world();
        let view = View::new(w, host.problems());
        let json = serde_json::to_string(&view).expect("json");
        assert_eq!(
            view.problems["blocked: reviewer-3"],
            "reviewer-3 is blocked: permission; the daemon cannot answer it"
        );
        assert_eq!(
            view.problems["errored: author-4"],
            "author-4 stopped on an error: usage limit reached; \
             the daemon sends continue 15 min after it"
        );
        let digests: Vec<String> = w
            .agents
            .values()
            .map(|a| a.secret_digest.clone().expect("every agent has one").0)
            .collect();
        assert_eq!(digests.len(), 6);
        for line in ["the clock strikes thirteen", "listening at midnight"] {
            assert!(json.contains(line), "{line} is not in {json}");
        }
        let left_out = [
            LIMITED_MS.to_string(),
            FOLDER_PATH.into(),
            READERS_PATH.into(),
            "the-luggage".into(),
            "the broom is missing".into(),
            "ring-the-bells".into(),
        ];
        for value in digests.iter().chain(&left_out) {
            assert!(!json.contains(value), "{value} is in {json}");
        }
    }

    /// The view's issue `id`.
    fn issue_of<'a>(view: &'a View, id: &str) -> &'a Issue {
        view.issues
            .iter()
            .find(|i| i.id == id)
            .unwrap_or_else(|| panic!("{id} is not in the view"))
    }

    /// The view's agent `id`.
    fn agent_of<'a>(view: &'a View, id: &str) -> &'a Agent {
        view.agents
            .iter()
            .find(|a| a.id.0 == id)
            .unwrap_or_else(|| panic!("{id} is not in the view"))
    }

    /// Views older daemons sent, each kept as it was sent.
    const BEFORE_130: &str = include_str!("../tests/fixtures/view-before-130.json");
    const BEFORE_161: &str = include_str!("../tests/fixtures/view-before-161.json");
    const AT_156: &str = include_str!("../tests/fixtures/view-156.json");

    /// `json` as the current view.
    fn parsed(json: impl ToString) -> View {
        serde_json::from_str(&json.to_string()).expect("a view")
    }

    #[test]
    fn older_and_incomplete_views_keep_their_known_fields() {
        every_older_daemons_view_parses();
        views_from_before_130_and_161_parse_keeping_each_points_text_and_reply();
        a_view_missing_a_list_or_with_a_word_this_build_lacks_parses_and_no_issue_is_past_an_unknown_point();
    }

    fn every_older_daemons_view_parses() {
        for old in [BEFORE_130, BEFORE_161, AT_156] {
            let view = parsed(old);
            assert!(!view.issues.is_empty(), "{old}");
            assert!(
                view.issues
                    .iter()
                    .all(|i| i.loop_word == StageWord::Unknown)
            );
            assert_eq!((view.held, view.held_since), (false, None));
            assert!(
                view.issues
                    .iter()
                    .all(|i| i.stopped.is_none() && i.stopped_since.is_none())
            );
            assert!(
                view.agents
                    .iter()
                    .all(|a| !a.stopped_by_person && a.stopped_at.is_none())
            );
            assert!(view.issues.iter().all(|i| i.assignable.is_empty()));
            assert!(view.agents.iter().all(|a| !a.assigned && !a.unassigned));
            assert_eq!(view.as_of_ms, None);
            assert!(!view.agents.is_empty(), "{old}");
            for a in &view.agents {
                assert_eq!(a.activity, None, "{}", a.id);
                assert_eq!(a.state_since_ms, None, "{}", a.id);
                assert!(a.recent.is_empty(), "{}", a.id);
                assert_eq!((a.context, a.usage), (None, None), "{}", a.id);
            }
        }
    }

    /// An agent started at `at_ms` in `world`, by `w`'s clock.
    fn start_at(w: &mut World, at_ms: u64, agent: &str, key: &str) {
        w.apply_at(
            at_ms,
            &Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new(agent),
                group: GroupId::new("night-watch"),
                role: Role::Reviewer,
                issue: Some(IssueId::new("watch", key)),
                machine: MachineId::new("pseudopolis"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: Some(RUNTIME.into()),
                model: None,
                session_id: None,
            },
        );
    }

    fn change_at(w: &mut World, at_ms: u64, agent: &str, state: AgentState) {
        w.apply_at(
            at_ms,
            &Event::AgentChanged {
                agent: AgentId::new(agent),
                state,
                lost: false,
            },
        );
    }

    fn working(doing: &str) -> AgentState {
        AgentState::Working {
            doing: doing.into(),
        }
    }

    #[test]
    fn agent_rows_track_state_changes_readings_and_runtime() {
        each_agent_line_and_minute_shows_its_state_from_when_the_word_changed_and_none_without_times();
        an_agents_readings_and_session_id_reach_the_view_and_come_back_on_replay();
        an_issue_has_its_last_change_time_an_agent_its_runtime_and_model_and_a_milestone_its_count_and_due_date();
        a_stopped_agents_line_goes_when_the_agent_has_left_that_state();
    }

    fn each_agent_line_and_minute_shows_its_state_from_when_the_word_changed_and_none_without_times()
     {
        {
            let view = View::new(&world(), &BTreeMap::new());
            let line = |id: &str| agent_of(&view, id).activity.clone();
            assert_eq!(line("author-2").as_deref(), Some("winding the clock"));
            assert_eq!(line("reviewer-3").as_deref(), Some("permission"));
            assert_eq!(line("author-4").as_deref(), Some("usage limit reached"));
            assert_eq!(line("refiner-1"), None, "idle");
            assert!(view.agents.iter().all(|a| a.id.0 != "author-5"));
            let mut w = world();
            change_at(
                &mut w,
                minute(60),
                "author-2",
                working(&format!("editing {FOLDER_PATH}/clock.rs")),
            );
            change_at(
                &mut w,
                minute(61),
                "author-4",
                AgentState::Errored {
                    line: String::new(),
                    limit: false,
                },
            );
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(
                agent_of(&view, "author-2").activity.as_deref(),
                Some("editing folder yard-1/clock.rs")
            );
            assert_eq!(agent_of(&view, "author-4").activity, None);
        }
        {
            let mut w = World::default();
            start_at(&mut w, minute(0), "reviewer-1", "4");
            change_at(&mut w, minute(1), "reviewer-1", working("reading the diff"));
            change_at(
                &mut w,
                minute(2),
                "reviewer-1",
                working("ringing the bells"),
            );
            let since =
                |w: &World| agent_of(&View::new(w, &BTreeMap::new()), "reviewer-1").state_since_ms;
            assert_eq!(since(&w), Some(minute(1)), "a new line in the same state");
            change_at(
                &mut w,
                minute(3) + 20_000,
                "reviewer-1",
                AgentState::Blocked {
                    reason: "permission".into(),
                },
            );
            assert_eq!(since(&w), Some(minute(3) + 20_000));
            assert_eq!(
                View::new(&w, &BTreeMap::new()).as_of_ms,
                Some(minute(3) + 20_000)
            );
        }
        {
            let zero: u64 = 1_800_000_000_000;
            let mut w = World::default();
            start_at(&mut w, zero + 5_000, "reviewer-1", "4");
            change_at(&mut w, zero + 10_000, "reviewer-1", working("reading"));
            change_at(
                &mut w,
                zero + 60_000 + 10_000,
                "reviewer-1",
                AgentState::Blocked {
                    reason: "permission".into(),
                },
            );
            change_at(
                &mut w,
                zero + 60_000 + 30_000,
                "reviewer-1",
                working("reading"),
            );
            change_at(
                &mut w,
                zero + 3 * 60_000 + 1,
                "reviewer-1",
                AgentState::Idle,
            );
            let view = View::new(&w, &BTreeMap::new());
            let recent = &agent_of(&view, "reviewer-1").recent;
            assert_eq!(recent.len(), 30);
            assert_eq!(
                recent[26..],
                [
                    Some(StateWord::Working),
                    Some(StateWord::Blocked),
                    Some(StateWord::Working),
                    Some(StateWord::Working),
                ],
                "blocked for 20 s inside a working minute shows blocked; idle came \
             after work in the last minute"
            );
            assert!(recent[..26].iter().all(Option::is_none), "{recent:?}");
        }
        {
            let events = [
                Event::AgentStarted {
                    effort: None,
                    brief: None,
                    base: None,
                    issue_text: None,
                    agent: AgentId::new("reviewer-1"),
                    group: GroupId::new("night-watch"),
                    role: Role::Reviewer,
                    issue: Some(IssueId::new("watch", "4")),
                    machine: MachineId::new("pseudopolis"),
                    folder: None,
                    fresh: None,
                    secret_digest: None,
                    runtime: None,
                    model: None,
                    session_id: None,
                },
                Event::AgentChanged {
                    agent: AgentId::new("reviewer-1"),
                    state: working(&format!(
                        "{}{}",
                        crate::redact::EXAMPLES["activity_prefix"],
                        "a".repeat(22)
                    )),
                    lost: false,
                },
            ];
            let (w, _) = World::replay(&events);
            let view = View::new(&w, &BTreeMap::new());
            let a = agent_of(&view, "reviewer-1");
            assert_eq!(view.as_of_ms, None);
            assert_eq!(a.state_since_ms, None);
            assert!(a.recent.is_empty());
            assert_eq!(
                a.activity.as_deref(),
                Some(crate::redact::EXAMPLES["activity"])
            );
        }
    }

    fn an_agents_readings_and_session_id_reach_the_view_and_come_back_on_replay() {
        {
            let view = View::new(&world(), &BTreeMap::new());
            let author = agent_of(&view, "author-2");
            assert_eq!(
                author.context,
                Some(Context {
                    tokens: 84_000,
                    window: Some(200_000)
                })
            );
            assert_eq!(
                author.usage,
                Some(Usage {
                    tokens: 1_250_000,
                    cost_cents: None
                })
            );
            assert_eq!(
                agent_of(&view, "reviewer-3").context.map(|c| c.window),
                Some(None),
                "a window the runtime does not know"
            );
            assert_eq!(
                agent_of(&view, "author-4").usage.and_then(|u| u.cost_cents),
                Some(1_234)
            );
            let refiner = agent_of(&view, "refiner-1");
            assert_eq!((refiner.context, refiner.usage), (None, None));
        }
        {
            let started = Event::AgentStarted {
                effort: None,
                brief: None,
                base: None,
                issue_text: None,
                agent: AgentId::new("author-1"),
                group: GroupId::new("night-watch"),
                role: Role::Author,
                issue: Some(IssueId::new("watch", "3")),
                machine: MachineId::new("pseudopolis"),
                folder: None,
                fresh: None,
                secret_digest: None,
                runtime: Some(RUNTIME.into()),
                model: None,
                session_id: Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427".into()),
            };
            let line = serde_json::to_string(&started).expect("json");
            let (w, _) = World::replay(&[serde_json::from_str::<Event>(&line).expect("reads")]);
            assert_eq!(
                w.agents[&AgentId::new("author-1")].session_id.as_deref(),
                Some("1b4e28ba-2fa1-41d2-883f-0016d3cca427")
            );
            let old: Event = serde_json::from_str(
            r#"{"AgentStarted":{"agent":"author-9","group":"night-watch","role":"Author","issue":null,"machine":"pseudopolis","folder":null}}"#,
        )
        .expect("an older line reads");
            let (w, _) = World::replay(&[old]);
            assert_eq!(w.agents[&AgentId::new("author-9")].session_id, None);
        }
    }

    fn views_from_before_130_and_161_parse_keeping_each_points_text_and_reply() {
        {
            let view = parsed(BEFORE_130);
            assert_eq!(view.milestones, []);
            assert!(
                view.issues
                    .iter()
                    .all(|i| i.checks.is_empty() && i.reviews.is_empty())
            );
        }
        {
            let view = parsed(BEFORE_161);
            let points: Vec<_> = issue_of(&view, "watch#4")
                .reviews
                .iter()
                .flat_map(|r| &r.points)
                .map(|p| (p.text.as_str(), p.reply.as_deref(), p.state))
                .collect();
            assert_eq!(
                points,
                [
                    ("the bell is cracked", Some("recast the bell"), None),
                    (
                        "the rope is frayed",
                        Some("the rope stays: it was checked"),
                        None
                    ),
                ]
            );
        }
    }

    /// Takes `key` out of every object in `json` that has it, and counts them.
    fn remove(json: &mut serde_json::Value, key: &str) -> usize {
        match json {
            serde_json::Value::Object(map) => {
                usize::from(map.remove(key).is_some())
                    + map.values_mut().map(|v| remove(v, key)).sum::<usize>()
            }
            serde_json::Value::Array(all) => all.iter_mut().map(|v| remove(v, key)).sum(),
            _ => 0,
        }
    }

    fn a_view_missing_a_list_or_with_a_word_this_build_lacks_parses_and_no_issue_is_past_an_unknown_point()
     {
        {
            let without = |view: &str, key: &str| {
                let mut json = serde_json::from_str(view).expect("json");
                assert!(remove(&mut json, key) > 0, "no {key}");
                parsed(json)
            };
            let mut json: serde_json::Value = serde_json::from_str(SNAPSHOT).expect("json");
            json.as_object_mut()
                .and_then(|view| view.remove("milestones"))
                .expect("milestones");
            assert_eq!(parsed(json).milestones, []);
            let legacy = without(SNAPSHOT, "workflow_stop_state");
            assert!(
                legacy
                    .issues
                    .iter()
                    .all(|i| i.workflow_stop.is_none() && i.workflow_stop_state == StopState::None)
            );
            let view = without(SNAPSHOT, "stages");
            assert!(view.projects.iter().all(|p| p.stages.is_empty()));
            assert!(view.issues.iter().all(|i| i.stages.is_empty()));
            assert!(
                without(SNAPSHOT, "column")
                    .issues
                    .iter()
                    .all(|i| i.column.is_none())
            );
            assert!(
                without(SNAPSHOT, "status")
                    .issues
                    .iter()
                    .all(|i| i.status == StatusWord::Unknown)
            );
            assert!(
                parsed(SNAPSHOT)
                    .issues
                    .iter()
                    .all(|i| i.close_kind.is_none())
            );
            let view = without(SNAPSHOT, "open_blockers");
            assert!(view.issues.iter().all(|i| i.open_blockers.is_empty()));
            let view = without(SNAPSHOT, "dependency_chain");
            assert!(view.issues.iter().all(|i| i.dependency_chain.is_empty()));
            let mut old = serde_json::to_value(&view).expect("old forms");
            old["issues"][0]["waits"] = serde_json::json!("a bell");
            old["issues"][1]["waits"] = serde_json::Value::Null;
            old["issues"][2]["waits"] =
                serde_json::json!([{"kind": "curfew", "words": "nightfall"}]);
            old["issues"][0]["workflow_stop_state"] = serde_json::json!("future");
            let mixed = parsed(old);
            assert_eq!(mixed.issues[0].workflow_stop_state, StopState::Unknown);
            assert_eq!(
                mixed.issues[0].waits,
                [Wait {
                    kind: WaitKind::Unknown,
                    words: "a bell".into()
                }]
            );
            assert!(mixed.issues[1].waits.is_empty());
            assert_eq!(
                mixed.issues[2].waits,
                [Wait {
                    kind: WaitKind::Unknown,
                    words: "nightfall".into()
                }]
            );
            let view = without(SNAPSHOT, "checks");
            assert!(view.issues.iter().all(|i| i.checks.is_empty()));
            let view = without(SNAPSHOT, "reviews");
            assert!(view.issues.iter().all(|i| i.reviews.is_empty()));
            let view = without(SNAPSHOT, "person_checks");
            assert!(view.issues.iter().all(|i| i.person_checks.is_empty()));
            let view = without(BEFORE_161, "replies");
            let mut points = view
                .issues
                .iter()
                .flat_map(|i| &i.reviews)
                .flat_map(|r| &r.points)
                .peekable();
            assert!(points.peek().is_some());
            assert!(points.all(|p| p.reply.is_none()));
        }
        {
            fn word<T: serde::de::DeserializeOwned>() -> T {
                serde_json::from_str(r#""polishing""#).expect("a word")
            }
            assert_eq!(word::<StageWord>(), StageWord::Unknown);
            assert_eq!(word::<StatusWord>(), StatusWord::Unknown);
            assert_eq!(word::<CloseKind>(), CloseKind::Unknown);
            assert_eq!(word::<StageKind>(), StageKind::Unknown);
            assert_eq!(word::<StageLook>(), StageLook::Unknown);
            assert_eq!(word::<StageRowState>(), StageRowState::Unknown);
            assert_eq!(word::<StateWord>(), StateWord::Unknown);
            assert_eq!(word::<VerdictWord>(), VerdictWord::Unknown);
            assert_eq!(word::<Cost>(), Cost::Unknown);
            assert_eq!(word::<Point>(), Point::Unknown);
            assert_eq!(word::<CheckState>(), CheckState::Unknown);
            assert_eq!(word::<PointState>(), PointState::Unknown);
        }
        {
            let mut json: serde_json::Value = serde_json::from_str(SNAPSHOT).expect("json");
            assert_eq!(json["issues"][0]["id"], "unseen#1");
            json["issues"][0]["loop_word"] = "polishing".into();
            let mut want = parsed(SNAPSHOT);
            want.issues[0].loop_word = StageWord::Unknown;
            assert_eq!(parsed(json), want);
        }
        {
            let w = world();
            let done = &w.issues[&IssueId::new("watch", "6")];
            assert!(Point::Merge.passed(done));
            assert!(!Point::Unknown.passed(done));
        }
    }

    fn an_issue_has_its_last_change_time_an_agent_its_runtime_and_model_and_a_milestone_its_count_and_due_date()
     {
        {
            let events = [
                added("watch", "fake", "ankh-morpork/watch"),
                synced("watch", "1", "Count the spoons", vec![]),
                synced("watch", "2", "Light the lamps", vec![]),
                Event::GroupCreated {
                    group: GroupId::new("night-watch"),
                    name: "Night Watch".into(),
                    projects: vec![ProjectId::new("watch")],
                    areas: Vec::new(),
                    milestones: Vec::new(),
                    refining_at_once: 1,
                    model: None,
                    queue_low: None,
                    investigate_every: None,
                    does: None,
                    agents: Default::default(),
                },
                Event::AgentStarted {
                    effort: None,
                    brief: None,
                    base: None,
                    issue_text: None,
                    agent: AgentId::new("refiner-1"),
                    group: GroupId::new("night-watch"),
                    role: Role::Refiner,
                    issue: Some(IssueId::new("watch", "1")),
                    machine: MachineId::new("pseudopolis"),
                    folder: None,
                    fresh: None,
                    secret_digest: None,
                    runtime: Some(RUNTIME.into()),
                    model: None,
                    session_id: None,
                },
                Event::AgentChanged {
                    agent: AgentId::new("refiner-1"),
                    state: AgentState::Working {
                        doing: "counting".into(),
                    },
                    lost: false,
                },
                synced("watch", "2", "Light every lamp", vec![]),
                synced("watch", "2", "Light every lamp", vec![]),
            ];
            let (w, _) =
                World::default().replay_at(events.iter().enumerate().map(|(n, e)| (minute(n), e)));
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(issue_of(&view, "watch#1").updated_ms, Some(minute(3)));
            assert_eq!(issue_of(&view, "watch#2").updated_ms, Some(minute(6)));
            let (w, _) = World::replay(&events);
            let view = View::new(&w, &BTreeMap::new());
            assert!(view.issues.iter().all(|i| i.updated_ms.is_none()));
        }
        {
            let mut w = world();
            w.apply(&Event::SettingSet {
                scope: Scope::Project(ProjectId::new("watch")),
                role: None,
                key: "model".into(),
                value: Value::Text("octavo".into()),
                by: "person".into(),
            });
            let old: Event = serde_json::from_str(
            r#"{"AgentStarted":{"agent":"author-9","group":"night-watch","role":"Author","issue":{"project":"watch","key":"7"},"machine":"pseudopolis","folder":null}}"#,
        )
        .expect("an older line reads");
            w.apply(&old);
            let view = View::new(&w, &BTreeMap::new());
            let runs = |id: &str| {
                let a = agent_of(&view, id);
                (a.runtime.as_deref(), a.model.as_deref())
            };
            assert_eq!(runs("author-2"), (Some(RUNTIME), Some(MODEL)));
            assert_eq!(runs("refiner-1"), (Some(RUNTIME), None));
            assert_eq!(runs("author-9"), (None, None));
        }
        {
            let mut w = world();
            let of = |view: &View, project: &str, id: &str| {
                view.milestones
                    .iter()
                    .find(|m| m.project.0 == project && m.id.0 == id)
                    .map(|m| (m.done, m.total, m.due.clone()))
            };
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(
                of(&view, "watch", "The Clacks"),
                Some((2, 7, Some("2026-12-12".into())))
            );
            assert_eq!(of(&view, "watch", "Snuff"), Some((0, 0, None)));
            assert_eq!(of(&view, "unseen", "The Clacks"), Some((0, 1, None)));
            w.apply(&Event::MilestoneSynced {
                project: ProjectId::new("watch"),
                milestone: MilestoneId::new("The Clacks"),
                due: None,
                number: None,
                open: false,
            });
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(of(&view, "watch", "The Clacks"), Some((2, 7, None)));
            assert_eq!(view.milestones.len(), 3);
        }
    }

    fn a_ruling_and_a_recorded_choice_have_their_cost_and_their_point_at_the_merge() {
        {
            let mut w = world();
            let of = |view: &View, id: u64| {
                let d = view.decisions.iter().find(|d| d.id == id).expect("listed");
                (d.cost, d.point.clone().map(|p| (p.at, p.passed)))
            };
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(
                of(&view, 3),
                (Some(Cost::High), Some((Point::Merge, false)))
            );
            assert_eq!(of(&view, 4), (Some(Cost::Low), Some((Point::Merge, true))));
            assert_eq!(of(&view, 1), (Some(Cost::Low), Some((Point::Merge, false))));
            w.issues
                .get_mut(&IssueId::new("watch", "4"))
                .expect("synced")
                .stage = Stage::Done;
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(of(&view, 3), (Some(Cost::High), Some((Point::Merge, true))));
            let old: Event = serde_json::from_str(
            r#"{"DecisionMade":{"decision":{"id":9,"issue":{"project":"watch","key":"3"},"by":"arbiter-6","kind":{"Ruling":{"approve":true}},"question":"Does watch#3 merge?","options":["merge","fix first"],"chosen":0,"reason":"it rings true","overturned_to":null}}}"#,
        )
        .expect("an older line reads");
            w.apply(&old);
            let view = View::new(&w, &BTreeMap::new());
            assert_eq!(of(&view, 9), (None, None));
        }
        {
            let mut w = world();
            let watch3 = IssueId::new("watch", "3");
            command(
                &mut w,
                "author-2",
                Command::Choose {
                    issue: watch3.clone(),
                    question: "Which key winds the clock?".into(),
                    options: vec!["brass".into(), "iron".into(), "the Librarian's".into()],
                    took: "iron".into(),
                    why: "the brass one is in the river".into(),
                    cost: Some("medium".into()),
                },
            );
            let of = |w: &World| {
                View::new(w, &BTreeMap::new())
                    .decisions
                    .into_iter()
                    .find(|d| d.id == 5)
                    .expect("listed after the four on record")
            };
            let d = of(&w);
            assert_eq!(
                (d.by.0.as_str(), d.issue.as_str(), d.chosen, &d.options),
                (
                    "author-2",
                    "watch#3",
                    2,
                    &vec!["brass".to_string(), "iron".into(), "the Librarian's".into()]
                )
            );
            assert_eq!(d.cost, Some(Cost::Medium));
            assert_eq!(
                d.point,
                Some(DecisionPoint {
                    at: Point::Merge,
                    passed: false
                })
            );
            let json = serde_json::to_value(&d).expect("serialises");
            assert_eq!(json["cost"], "medium");
            assert_eq!(
                json["point"],
                serde_json::json!({"at": "merge", "passed": false})
            );
            let mut stage = |s| w.issues.get_mut(&watch3).expect("synced").stage = s;
            stage(Stage::Merging);
            assert_eq!(of(&w).point.map(|p| p.passed), Some(false));
            w.issues.get_mut(&watch3).expect("synced").stage = Stage::Done;
            assert_eq!(of(&w).point.map(|p| p.passed), Some(true));
        }
    }

    #[test]
    fn project_and_area_rows_identify_repositories_issues_and_pull_requests() {
        a_project_has_the_addresses_of_its_issues_and_code();
        each_project_says_how_many_of_its_own_issues_are_done();
        an_areas_issue_lists_its_pull_requests_in_merge_order_and_its_ended_agents_use_by_role();
    }

    fn a_project_has_the_addresses_of_its_issues_and_code() {
        let view = View::new(&world(), &BTreeMap::new());
        let watch = &view
            .projects
            .iter()
            .find(|p| p.id.0 == "watch")
            .expect("watch");
        assert_eq!(
            watch.issues_url.as_deref(),
            Some("https://tracker.example.com/ankh-morpork/watch/issues")
        );
        assert_eq!(
            watch.code_url.as_deref(),
            Some("https://git.example.com/ankh-morpork/watch")
        );
        assert_eq!(
            watch.area.as_ref().and_then(|a| a.issues_url.as_deref()),
            Some("https://tracker.example.com/browse/AM")
        );
        let unseen = &view
            .projects
            .iter()
            .find(|p| p.id.0 == "unseen")
            .expect("unseen");
        assert_eq!((&unseen.issues_url, &unseen.code_url), (&None, &None));
    }

    fn each_check_shows_its_state() {
        let view = View::new(&world(), &BTreeMap::new());
        let states: Vec<(&str, Option<CheckState>)> = issue_of(&view, "watch#5")
            .checks
            .iter()
            .map(|c| (c.done_when.as_str(), c.state))
            .collect();
        assert_eq!(
            states,
            [
                ("the cobbles are clear", Some(CheckState::Passed)),
                ("the drains run", Some(CheckState::Running)),
                ("the leaves are bagged", Some(CheckState::Waiting)),
                ("the corner smells of nothing", Some(CheckState::Failed)),
            ]
        );
        assert_eq!(
            issue_of(&view, "watch#4").checks,
            [Check {
                done_when: "the clock strikes thirteen".into(),
                proven_by: "listening at midnight".into(),
                state: Some(CheckState::Running),
            }]
        );
        assert_eq!(issue_of(&view, "watch#1").checks, []);
    }

    /// Events that bring `watch#4` to its first ready, with its refiner, author
    /// and reviewer started: `older` lines for a log from before checks and points
    /// had states, or else a plan with two checks sent by its refiner.
    fn to_the_first_ready(older: bool) -> World {
        let watch4 = IssueId::new("watch", "4");
        let started = |agent: &str, role| Event::AgentStarted {
            effort: None,
            brief: None,
            base: None,
            issue_text: None,
            agent: AgentId::new(agent),
            group: GroupId::new("night-watch"),
            role,
            issue: Some(watch4.clone()),
            machine: MachineId::new("pseudopolis"),
            folder: None,
            fresh: None,
            secret_digest: None,
            runtime: None,
            model: None,
            session_id: None,
        };
        let events = [
            added("watch", "fake", "ankh-morpork/watch"),
            Event::FolderAdded {
                folder: FolderId::new("yard-1"),
                project: ProjectId::new("watch"),
                machine: MachineId::new("pseudopolis"),
                path: FOLDER_PATH.into(),
                kind: Default::default(),
            },
            Event::GroupCreated {
                group: GroupId::new("night-watch"),
                name: "Night Watch".into(),
                projects: vec![ProjectId::new("watch")],
                areas: Vec::new(),
                milestones: Vec::new(),
                refining_at_once: 2,
                model: None,
                queue_low: None,
                investigate_every: None,
                does: None,
                agents: Default::default(),
            },
            synced("watch", "4", "Ring the bells", vec![]),
            started("refiner-1", Role::Refiner),
        ];
        let (mut w, _) = World::replay(&events);
        if older {
            w.apply(&older_line(
                r#"{"PlanWritten":{"issue":{"project":"watch","key":"4"},"plan":{"checks":[{"done_when":"the bell rings at midnight","proven_by":"listening at the tower"}]}}}"#,
            ));
        } else {
            let plan = Plan {
                checks: vec![
                    model::Check::new("the bell rings at midnight", "listening at the tower"),
                    model::Check::new("the rope holds", "hanging a troll from it"),
                ],
                ..Plan::default()
            };
            command(
                &mut w,
                "refiner-1",
                Command::Plan {
                    issue: watch4.clone(),
                    plan,
                },
            );
        }
        for (agent, role) in [("author-2", Role::Author), ("reviewer-3", Role::Reviewer)] {
            w.apply(&started(agent, role));
        }
        w
    }

    /// An event line as a log from before checks and points had states holds it.
    fn older_line(line: &str) -> Event {
        serde_json::from_str(line).expect("an older line reads")
    }

    /// Runs `command` as agent `by`, applying the events it becomes. A reviewer
    /// hears of its round first.
    fn command(w: &mut World, by: &str, command: Command) {
        if matches!(command, Command::Review { .. }) {
            w.apply(&Event::Told {
                issue: IssueId::new("watch", "4"),
                upto: 0,
            });
        }
        for e in w
            .events(Some(&AgentId::new(by)), &command)
            .unwrap_or_else(|e| panic!("{by}'s command is refused: {e}"))
        {
            w.apply(&e);
        }
    }

    fn ready(replies: &[&str]) -> Command {
        Command::Ready {
            issue: IssueId::new("watch", "4"),
            pull: Some("41".into()),
            pulls: BTreeMap::new(),
            replies: replies.iter().map(ToString::to_string).collect(),
        }
    }

    fn block(points: &[&str], open: Vec<usize>) -> Command {
        Command::Review {
            issue: IssueId::new("watch", "4"),
            verdict: Verdict::Block {
                points: points.iter().map(ToString::to_string).collect(),
            },
            failed: Vec::new(),
            open,
        }
    }

    fn points_show_their_reply_and_state_and_an_older_log_gives_none() {
        {
            let mut w = to_the_first_ready(false);
            command(&mut w, "author-2", ready(&[]));
            command(
                &mut w,
                "reviewer-3",
                block(&["the bell is cracked", "the rope is frayed"], Vec::new()),
            );
            command(
                &mut w,
                "author-2",
                ready(&["recast the bell", "the rope stays: it was checked"]),
            );
            command(&mut w, "reviewer-3", block(&[], vec![2]));
            let view = View::new(&w, &BTreeMap::new());
            let point = |text: &str, reply: Option<&str>, state| ReviewPoint {
                text: text.into(),
                reply: reply.map(String::from),
                state: Some(state),
            };
            let round = |round, points| Review {
                round,
                reviewer: Some(AgentId::new("reviewer-3")),
                verdict: VerdictWord::Block,
                points,
            };
            assert_eq!(
                issue_of(&view, "watch#4").reviews,
                [
                    round(
                        1,
                        vec![
                            point(
                                "the bell is cracked",
                                Some("recast the bell"),
                                PointState::Resolved
                            ),
                            point(
                                "the rope is frayed",
                                Some("the rope stays: it was checked"),
                                PointState::Open
                            ),
                        ]
                    ),
                    round(2, vec![point("the rope is frayed", None, PointState::Open)]),
                ]
            );
        }
        {
            let mut w = to_the_first_ready(true);
            for line in [
                r#"{"PullRequestReady":{"issue":{"project":"watch","key":"4"},"pull":"41"}}"#,
                r#"{"ReviewFinished":{"issue":{"project":"watch","key":"4"},"round":1,"verdict":{"Block":{"points":["the bell is cracked","the rope is frayed"]}}}}"#,
                r#"{"PullRequestReady":{"issue":{"project":"watch","key":"4"},"pull":"41"}}"#,
                r#"{"ChecksFinished":{"issue":{"project":"watch","key":"4"},"passed":false}}"#,
                r#"{"PullRequestReady":{"issue":{"project":"watch","key":"4"},"pull":"41"}}"#,
                r#"{"ReviewFinished":{"issue":{"project":"watch","key":"4"},"round":2,"verdict":"Approve"}}"#,
            ] {
                w.apply(&older_line(line));
            }
            let view = View::new(&w, &BTreeMap::new());
            let i = issue_of(&view, "watch#4");
            assert_eq!(i.reviews.len(), 2, "{i:?}");
            assert!(i.checks.iter().all(|c| c.state.is_none()), "{i:?}");
            let points = &i.reviews[0].points;
            assert_eq!(points.len(), 2, "{i:?}");
            assert!(
                points
                    .iter()
                    .all(|p| p.reply.is_none() && p.state.is_none()),
                "{i:?}"
            );
            let json = serde_json::to_value(i).expect("json");
            assert_eq!(json["checks"][0]["state"], serde_json::Value::Null);
            for field in ["reply", "state"] {
                assert_eq!(
                    json["reviews"][0]["points"][1][field],
                    serde_json::Value::Null
                );
            }
        }
    }

    #[test]
    fn a_folders_path_in_a_line_point_reply_or_check_is_written_as_the_folders_id() {
        {
            let mut w = world();
            for (id, path) in [
                ("bare", "work"),
                ("inner", "/srv/pseudopolis-yard/watch/ui/"),
            ] {
                w.apply(&Event::FolderAdded {
                    folder: FolderId::new(id),
                    project: ProjectId::new("watch"),
                    machine: MachineId::new("pseudopolis"),
                    path: path.into(),
                    kind: Default::default(),
                });
            }
            w.apply(&Event::AgentChanged {
                agent: AgentId::new("author-2"),
                state: AgentState::Working {
                    doing: format!("reading {FOLDER_PATH}/clock.rs and {FOLDER_PATH}/ui/face.rs"),
                },
                lost: false,
            });
            let problems = [
                (
                    "run author-2",
                    format!("cannot trust {FOLDER_PATH} on pseudopolis: denied"),
                ),
                (
                    "start a author on watch#3",
                    "cannot trust work: no work folder".to_string(),
                ),
            ]
            .map(|(key, line)| (key.to_string(), line))
            .into();
            let view = View::new(&w, &problems);
            assert_eq!(
                view.problems["run author-2"],
                "cannot trust folder yard-1 on pseudopolis: denied"
            );
            assert_eq!(
                view.problems["start a author on watch#3"],
                "cannot trust folder bare: no work folder"
            );
            let author = view.agents.iter().find(|a| a.id.0 == "author-2");
            assert_eq!(
                author.map(|a| a.state_text.as_str()),
                Some("working: reading folder yard-1/clock.rs and folder inner/face.rs")
            );
        }
        {
            let mut w = to_the_first_ready(false);
            let point = format!("{FOLDER_PATH}/clock.rs:12 drops the round");
            let reply = format!("{FOLDER_PATH}/clock.rs:12 keeps it now");
            command(&mut w, "author-2", ready(&[]));
            command(&mut w, "reviewer-3", block(&[&point], Vec::new()));
            command(&mut w, "author-2", ready(&[&reply]));
            let watch4 = IssueId::new("watch", "4");
            let planned = w.issues.get_mut(&watch4).and_then(|i| i.plan.as_mut());
            let check = &mut planned.expect("a plan").checks[0];
            check.done_when = format!("{FOLDER_PATH}/clock.rs keeps the round");
            check.proven_by = format!("grep round {FOLDER_PATH}/clock.rs");
            let view = View::new(&w, &BTreeMap::new());
            let i = issue_of(&view, "watch#4");
            let shown = &i.reviews[0].points[0];
            assert_eq!(shown.text, "folder yard-1/clock.rs:12 drops the round");
            assert_eq!(
                shown.reply.as_deref(),
                Some("folder yard-1/clock.rs:12 keeps it now")
            );
            assert_eq!(
                i.checks[0].done_when,
                "folder yard-1/clock.rs keeps the round"
            );
            assert_eq!(i.checks[0].proven_by, "grep round folder yard-1/clock.rs");
            let json = serde_json::to_string(&view).expect("json");
            assert!(!json.contains(FOLDER_PATH), "{json}");
            let kept = &w.issues[&watch4].reviews[0];
            assert_eq!((&kept.points, &kept.replies), (&vec![point], &vec![reply]));
        }
    }

    fn a_stopped_agents_line_goes_when_the_agent_has_left_that_state() {
        let mut host = ticked();
        host.handle(
            1,
            Event::AgentChanged {
                agent: AgentId::new("reviewer-3"),
                state: AgentState::Ended,
                lost: false,
            },
        )
        .expect("ended");
        assert!(host.problems().contains_key("blocked: reviewer-3"));
        let view = View::new(host.world(), host.problems());
        assert!(!view.problems.contains_key("blocked: reviewer-3"));
        assert!(view.problems.contains_key("errored: author-4"));
    }

    fn each_project_says_how_many_of_its_own_issues_are_done() {
        let (w, problems) = (world(), problems());
        let view = View::new(&w, &problems);
        let done: Vec<(String, usize)> = view
            .projects
            .iter()
            .map(|p| (p.id.to_string(), p.done))
            .collect();
        assert_eq!(
            view.projects.iter().map(|p| p.done).sum::<usize>(),
            view.done
        );
        assert!(done.iter().any(|(_, n)| *n > 0), "{done:?}");
        for issue in w.issues.values().filter(|i| i.stage == Stage::Done) {
            let p = view
                .projects
                .iter()
                .find(|p| p.id == issue.id.project)
                .expect("its project");
            assert!(p.done > 0, "{}", p.id);
        }
    }

    #[test]
    fn text_and_view_agree_on_names_and_state_words() {
        the_text_form_and_the_view_name_the_same_open_issues_and_agents();
        every_stage_agent_state_check_state_and_point_state_has_a_word_of_its_own();
    }

    fn the_text_form_and_the_view_name_the_same_open_issues_and_agents() {
        let (w, problems) = (world(), problems());
        let view = View::new(&w, &problems);
        let text = text::text(&w, &problems);
        let section = |head: &str| -> Vec<&str> {
            text.lines()
                .skip_while(|line| *line != head)
                .skip(1)
                .map_while(|line| line.strip_prefix("  "))
                .collect()
        };
        let first = |line: &str| {
            let word = line.split_whitespace().next().unwrap_or_default();
            word.trim_end_matches(':').to_string()
        };
        let mut issues = section("Issues");
        assert_eq!(
            issues.pop(),
            Some(format!("and {} done", view.done).as_str())
        );
        assert_eq!(view.done, 2);
        assert_eq!(
            issues.into_iter().map(first).collect::<Vec<_>>(),
            view.issues.iter().map(|i| i.id.clone()).collect::<Vec<_>>()
        );
        assert_eq!(
            section("Agents").into_iter().map(first).collect::<Vec<_>>(),
            view.agents
                .iter()
                .map(|a| a.id.0.clone())
                .collect::<Vec<_>>()
        );
    }

    fn every_stage_agent_state_check_state_and_point_state_has_a_word_of_its_own() {
        fn words<T: Serialize>(all: impl IntoIterator<Item = T>) -> Vec<String> {
            all.into_iter()
                .map(|w| serde_json::to_string(&w).expect("a word"))
                .map(|w| w.trim_matches('"').to_string())
                .collect()
        }
        let stages = [
            Stage::New,
            Stage::Refining,
            Stage::Ready,
            Stage::Working,
            Stage::InReview { round: 1 },
            Stage::Fixing { round: 1 },
            Stage::Arbitration { round: 1 },
            Stage::Merging,
            Stage::Done,
        ];
        assert_eq!(
            words(stages.map(StageWord::from)),
            [
                "new",
                "refining",
                "ready",
                "working",
                "in_review",
                "fixing",
                "arbitration",
                "merging",
                "done"
            ]
        );
        let states = [
            AgentState::Working {
                doing: String::new(),
            },
            AgentState::Idle,
            AgentState::Blocked {
                reason: "permission".into(),
            },
            AgentState::Errored {
                line: String::new(),
                limit: false,
            },
            AgentState::Ended,
            AgentState::Unknown,
        ];
        assert_eq!(
            words(states.iter().map(StateWord::from)),
            ["working", "idle", "blocked", "errored", "ended", "unknown"]
        );
        assert_eq!(text::agent_state(&AgentState::Unknown), "unknown");
        assert_eq!(activity(&World::default(), &AgentState::Unknown), None);
        assert_eq!(
            words([
                CheckState::Passed,
                CheckState::Running,
                CheckState::Waiting,
                CheckState::Failed
            ]),
            ["passed", "running", "waiting", "failed"]
        );
        assert_eq!(
            words([PointState::Open, PointState::Resolved]),
            ["open", "resolved"]
        );
    }

    fn an_areas_issue_lists_its_pull_requests_in_merge_order_and_its_ended_agents_use_by_role() {
        {
            let repos = [ProjectId::new("ui"), ProjectId::new("api")];
            let mut events = vec![
                added("ui", "", "guild/ui"),
                added("api", "", "guild/api"),
                Event::AreaDefined {
                    area: ProjectId::new("guild"),
                    name: "The Guild".into(),
                    projects: repos.to_vec(),
                    tracker: "fake".into(),
                    tracker_name: "GLD".into(),
                },
                synced("guild", "GLD-1", "Mend the sign", vec![]),
            ];
            let id = IssueId::new("guild", "GLD-1");
            events.push(Event::PlanWritten {
                issue: id.clone(),
                plan: Plan::default(),
            });
            let (mut w, _) = World::replay(&events);
            let i = w.issues.get_mut(&id).expect("synced");
            i.plan = Some(Plan {
                repos: repos.to_vec(),
                ..Plan::default()
            });
            i.pulls = [
                (repos[1].clone(), "34".into()),
                (repos[0].clone(), "12".into()),
            ]
            .into();
            i.merged = [repos[0].clone()].into();
            let view = View::new(&w, &BTreeMap::new());
            let pull = |repo: &str, number: &str, merged| Pull {
                repo: ProjectId::new(repo),
                number: number.into(),
                merged,
                url: None,
            };
            assert_eq!(
                view.issues[0].pulls,
                [pull("ui", "12", true), pull("api", "34", false)]
            );
            for p in &view.projects {
                assert_eq!(p.tracker_name, None);
                assert_eq!(p.area.as_ref().map(|a| a.name.as_str()), Some("The Guild"));
            }
        }
        {
            let (w, _) = World::replay(&crate::used::tests::sums());
            let view = View::new(&w, &BTreeMap::new());
            let used = |role: &str, runtime: &str, model: &str, agents, tokens, cost_cents| {
                crate::used::RoleUse {
                    role: role.into(),
                    runtime: Some(runtime.into()),
                    model: Some(model.into()),
                    agents,
                    tokens,
                    cost_cents,
                }
            };
            assert_eq!(
                view.issues[0].used,
                [
                    used("author", "vimes", "sonnet", 2, 180_000, Some(300)),
                    used("reviewer", "carrot", "gpt-5", 1, 50_000, None),
                ]
            );
            let json = serde_json::to_value(&view).expect("json");
            assert_eq!(
                json["issues"][0]["used"][0]["cost_cents"],
                serde_json::json!(300)
            );
            assert!(json["issues"][0]["used"][1].get("cost_cents").is_none());
        }
    }

    /// A client's lease, record and text writes, each of the kinds
    /// [`shows`] leaves out.
    fn client_writes() -> Vec<Event> {
        let ankh = crate::ids::ProjectId::new("ankh");
        let lease = |holder: Option<model::LeaseHolder>, epoch| model::ClientLease {
            project: ankh.clone(),
            kind: "drive".into(),
            key: "vimes".into(),
            holder,
            epoch,
            until_ms: 1_000,
        };
        let held = Some(model::LeaseHolder {
            machine: MachineId::new("pseudopolis"),
            pid: 12,
        });
        vec![
            Event::LeaseTaken {
                lease: lease(held, 1),
            },
            Event::LeaseGiven {
                lease: lease(None, 1),
            },
            Event::LeaseLapsed {
                lease: lease(None, 1),
            },
            Event::RecordSet {
                record: crate::records::Record {
                    project: ankh.clone(),
                    kind: "summary".into(),
                    key: "watch".into(),
                    version: 1,
                    at_ms: 1_000,
                    body: Some(serde_json::json!({"open": 3})),
                },
            },
            Event::RecordRemoved {
                project: ankh.clone(),
                kind: "summary".into(),
                key: "watch".into(),
                version: 1,
                at_ms: 2_000,
            },
            Event::TextKept {
                project: ankh,
                key: "brief".into(),
                version: 1,
                at_ms: 3_000,
            },
        ]
    }

    #[test]
    fn client_writes_only_publish_visible_changes() {
        a_clients_write_changes_nothing_shown_and_the_host_counts_only_shown_events();
        client_writes_compare_only_what_the_narrow_comparison_reads_until_a_shown_event_or_the_whole_period();
    }

    fn a_clients_write_changes_nothing_shown_and_the_host_counts_only_shown_events() {
        {
            let mut w = crate::text::stages::split();
            let without_time = |w: &World| View {
                as_of_ms: None,
                own_machine: None,
                ..View::new(w, &BTreeMap::new())
            };
            let before = without_time(&w);
            for event in client_writes() {
                assert!(!shows(&event), "{} is shown", event.kind());
                w.apply_at(5_000, &event);
                assert_eq!(
                    without_time(&w),
                    before,
                    "{} changed the view",
                    event.kind()
                );
            }
            assert!(shows(&Event::Held));
        }
        {
            let mut host = Host::new(crate::text::stages::split(), Vec::new());
            let shown = host.shown();
            for event in client_writes() {
                host.handle(5_000, event).expect("applied");
            }
            assert_eq!(host.shown(), shown);
            host.handle(6_000, Event::Held).expect("applied");
            assert_eq!(host.shown(), shown + 1);
        }
    }

    fn client_writes_compare_only_what_the_narrow_comparison_reads_until_a_shown_event_or_the_whole_period()
     {
        {
            let mut w = crate::text::stages::split();
            for event in client_writes() {
                let mut whole = crate::objects::Snapshot::of(&w);
                let mut narrow = whole.clone();
                w.apply_at(5_000, &event);
                assert_eq!(
                    narrow.diff_client_writes(&w),
                    whole.diff(&w),
                    "{} changed more than the narrow comparison reads",
                    event.kind()
                );
            }
        }
        {
            let mut host = Host::new(crate::text::stages::split(), Vec::new());
            host.flush(10_000).expect("flushed");
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 1,
                    narrow: 0
                }
            );
            for (n, event) in client_writes().into_iter().enumerate() {
                let at = 10_001 + n as u64;
                host.handle(at, event).expect("applied");
                host.flush(at).expect("flushed");
            }
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 0,
                    narrow: 6
                }
            );
            host.handle(10_100, Event::Held).expect("applied");
            host.flush(10_100).expect("flushed");
            host.flush(10_200).expect("flushed");
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 1,
                    narrow: 1
                }
            );
            host.flush(10_100 + crate::host::WHOLE_DIFF_EVERY_MS)
                .expect("flushed");
            assert_eq!(
                host.take_diffs(),
                crate::host::Diffs {
                    whole: 1,
                    narrow: 0
                }
            );
        }
    }
}
