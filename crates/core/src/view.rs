//! The loop's state as data, for a front end: what the text form lists, in the
//! same order, as plain fields that need none of the loop's logic to draw, and
//! what the desktop window shows beside it: when each issue last changed, its
//! plan's checks with each one's state, its review rounds with the author's
//! reply to each point and whether the next round resolved it, each agent's
//! runtime and model, milestones with their progress and due dates, what
//! overturning a decision costs, where each project's issues and code are,
//! whether a person has held the daemon, which agents a person stopped and
//! which issues start no agent until a person starts them again, and for each
//! agent its own line, how long it has been in its state, the state it held in
//! each of the last 30 minutes, and the latest reading of its session's
//! context and usage.
//! A state the log does not hold, as in a log from before states were kept, is
//! null: the window then draws no status tag, and no word stands in for it.
//! Times are in milliseconds since 1970 and dates are `YYYY-MM-DD`; the window
//! works out "4 min ago" with its own clock.
//!
//! The desktop app reads it, and `temet-work status --json` prints it. It is
//! built from named fields, so what the log holds for the loop alone stays out:
//! an agent's secret digest and limit marks, folder paths, a plan's settings and
//! repositories, what an author is to fix, settings, rules and the waiting list.
//! The problem lines, the agents' state lines, the plan's checks, the review
//! points and the author's replies are free text that may name a work folder's
//! path, so they are taken without it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::host;
use crate::ids::{AgentId, FolderId, GroupId, MachineId, MilestoneId, ProjectId};
use crate::model::{self, AgentState, CheckState, Cost, Point, PointState, Stage};
use crate::text;
use crate::world::World;

/// The state, with what is wrong now. Done issues are counted, not listed.
///
/// A front end may be built from a newer or an older core than the daemon it
/// asks, so a change to the view, or to a type it holds, keeps both reading:
///
/// - A field added from now on is an `Option` or carries `#[serde(default)]`,
///   so a view from a daemon that does not send it still parses.
/// - An enum of words has an `#[serde(other)]` `Unknown` variant, so a word a
///   newer daemon adds does not cost the whole view.
/// - A field whose form changes still reads the old form, as [`Review`] does.
///
/// The tests parse views older daemons sent (`tests/fixtures/view-*.json`).
/// Those files are never written again.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct View {
    /// The projects, by id.
    pub projects: Vec<Project>,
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
    /// Whether a person has held the daemon: no issue is taken, no investigation
    /// starts, and an issue with nothing merged gets no new agent, fix, review or
    /// merge until a person resumes it. False in a view from a daemon that has no
    /// hold.
    #[serde(default)]
    pub held: bool,
    /// When the hold began, in milliseconds since 1970; null while the daemon is
    /// not held, or when its log does not say.
    #[serde(default)]
    pub held_since: Option<u64>,
    /// The time of the last event the daemon applied with a time, in
    /// milliseconds since 1970: each agent's `recent` ends with its minute, and a
    /// front end moves the series on from it with its own clock. Null for a world
    /// replayed without times, and in a view from a daemon that does not send it.
    #[serde(default)]
    pub as_of_ms: Option<u64>,
    /// Each account's limits and usage windows, as the fields `limits` and
    /// `usage` of the view's JSON. Boxed, since a view travels inside every
    /// reply: the lists cost a reply one pointer.
    #[serde(flatten)]
    pub accounts: Box<Accounts>,
    /// What came of the reviews and rulings, as the field `outcomes` of the
    /// view's JSON; boxed like `accounts`.
    #[serde(flatten)]
    pub judged: Box<Judged>,
}

/// What came of the review verdicts and arbiter rulings, the part of a [`View`]
/// that follows the accounts'.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Judged {
    /// How many verdicts and rulings came to each outcome, by role and by the
    /// `[[agent]]` the agent ran as, summed over every issue the daemon holds,
    /// done ones too. Absent while none is settled, and in a view from a daemon
    /// that does not count them.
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

/// The accounts' part of a [`View`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Accounts {
    /// Each account whose usage limit has not reset, by account: no agent
    /// starts on it until `opens_ms`. Empty in a view from a daemon that does
    /// not send it.
    #[serde(default)]
    pub limits: Vec<Limit>,
    /// Each account's usage windows as its runtime last reported them
    /// ([`crate::World::usage`]), by account and length. Empty in a view from a
    /// daemon that does not send it.
    #[serde(default)]
    pub usage: Vec<UsageWindow>,
}

/// One usage window of an account ([`crate::World::usage`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageWindow {
    /// The account's runtime.
    pub runtime: String,
    /// The account's machine.
    pub machine: MachineId,
    /// The declared account's name; none for the daemon's own sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The window's length in minutes.
    pub mins: u32,
    /// The whole percent used.
    pub used: u16,
    /// When it resets, in milliseconds since 1970.
    pub resets_ms: u64,
    /// When the runtime last gave these figures, in milliseconds since 1970.
    pub seen_ms: u64,
}

/// An account's usage limit ([`crate::World::limits`]).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limit {
    /// The account's runtime.
    pub runtime: String,
    /// The account's machine.
    pub machine: MachineId,
    /// The declared account's name; none for the daemon's own sign-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// When the limit resets, as the agent's error line gave it, in
    /// milliseconds since 1970.
    pub resets_ms: u64,
    /// When agents start on the account again, in milliseconds since 1970.
    pub opens_ms: u64,
}

/// A project.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Project {
    /// Its id.
    pub id: ProjectId,
    /// Its tracker's name for it; none when its issues come from its area.
    pub tracker_name: Option<String>,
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
    /// How many of its issues are done.
    pub done: usize,
    /// How many issues it has, done ones too. An issue closed in the tracker
    /// before temet-work first synced it is not counted.
    pub total: usize,
    /// Its due date as `YYYY-MM-DD`; none when its tracker gives none or does
    /// not list it as open.
    pub due: Option<String>,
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

/// An issue that is not done.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// `project#key`, as commands take it.
    pub id: String,
    /// Its title.
    pub title: String,
    /// Where it is in the loop, in a fixed word.
    pub stage: StageWord,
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
    /// The stages a person may move it to with `move`, in the loop's order:
    /// those [`World::may_move`] takes, the rule the command is checked by.
    /// Empty when the rule refuses every move, and in a view from a daemon that
    /// has no `move`.
    #[serde(default)]
    pub moves: Vec<StageWord>,
    /// The agent a person stopped on it (`temet-work stop AGENT`), while no
    /// agent starts on it until a person starts it again (`temet-work start
    /// ISSUE`): the first stopped since it last started. Null when it is not
    /// stopped, and in a view from a daemon that has no stop.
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
    /// Why it never moves on while no group does its next stage, as
    /// [`World::waits`] says it: "no group authors rota's Next issues". Null
    /// while a group does, and in a view from a daemon that does not send it.
    #[serde(default)]
    pub waits: Option<String>,
    /// The notes on it, oldest first, each text cut at 1,000 characters
    /// (`temet-work notes ISSUE` prints them whole); none from a daemon that
    /// has no notes.
    #[serde(default)]
    pub notes: Vec<NoteLine>,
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

impl MessageLine {
    /// The message as the view carries it.
    pub fn of(m: &crate::model::Message) -> Self {
        let mut chars = m.text.chars();
        let text: String = chars.by_ref().take(1000).collect();
        Self {
            n: m.n,
            from: m.from.clone(),
            from_role: m.from_role.name().to_string(),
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
    /// repository's address; null otherwise, and in a view from a daemon that
    /// does not send it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Where an issue is in the loop, as one word. They sort in the loop's order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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
    #[serde(other)]
    Unknown,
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

/// One agent session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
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
    /// agent's line, a blocked agent's reason, an errored agent's line when it
    /// has one. Null for an idle or ended agent, for an empty line, and in a
    /// view from a daemon that does not send it. A front end shows this and
    /// parses no text.
    #[serde(default)]
    pub activity: Option<String>,
    /// When its state word last changed, in milliseconds since 1970: the time
    /// of the event after which it did. A new line from a working agent does
    /// not change it. Null when that event had no time, and in a view from a
    /// daemon that does not send it.
    #[serde(default)]
    pub state_since_ms: Option<u64>,
    /// Its state in each of the last 30 minutes, oldest first, ending with the
    /// minute of the view's `as_of_ms`: the state that most needs a person
    /// among those it held in that minute (blocked, errored, working, idle,
    /// ended), null before it started. Empty when the view has no time, and
    /// in a view from a daemon that does not send it.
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

impl View {
    /// The view of `world`, with what is wrong now.
    pub fn new(world: &World, problems: &BTreeMap<String, String>) -> Self {
        Self {
            projects: world.projects.values().map(|p| project(world, p)).collect(),
            milestones: milestones(world),
            groups: world.groups.values().map(group).collect(),
            issues: world
                .issues
                .values()
                .filter(|i| i.stage != Stage::Done)
                .map(|i| issue(world, i))
                .collect(),
            done: world
                .issues
                .values()
                .filter(|i| i.stage == Stage::Done)
                .count(),
            // Open work's: a store loads a done issue's ended agents only
            // when `temet-work issue` reads that issue.
            agents: world
                .agents
                .values()
                .filter(|a| world.open_agent(a))
                .map(|a| agent(world, a))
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
            accounts: Box::new(Accounts {
                limits: world
                    .limits
                    .iter()
                    .map(|(a, l)| Limit {
                        runtime: a.runtime.clone(),
                        machine: a.machine.clone(),
                        account: a.name.clone(),
                        resets_ms: l.resets_ms,
                        opens_ms: l.opens_ms,
                    })
                    .collect(),
                usage: world
                    .usage
                    .iter()
                    .flat_map(|(a, windows)| {
                        windows.values().map(|w| UsageWindow {
                            runtime: a.runtime.clone(),
                            machine: a.machine.clone(),
                            account: a.name.clone(),
                            mins: w.window_mins,
                            used: w.used,
                            resets_ms: w.resets_ms,
                            seen_ms: world.usage_confirmed_ms(a, w),
                        })
                    })
                    .collect(),
            }),
            judged: Box::new(Judged {
                outcomes: outcomes(world),
            }),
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
            due: world
                .milestones
                .get(project)
                .and_then(|listed| listed.get(id))
                .cloned()
                .flatten(),
            project: project.clone(),
            id: id.clone(),
            done,
            total,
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
        .filter_map(|a| host::stopped(a, String::new))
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
    let mut folders: Vec<&model::Folder> = world.folders.values().collect();
    // Longest first, so a folder inside another is replaced whole.
    folders.sort_by_key(|f| std::cmp::Reverse(f.path.len()));
    let mut line = line.to_string();
    for f in folders {
        let named = format!("folder {}", f.id);
        let path = f.path.trim_end_matches('/');
        if path.contains('/') {
            line = line.replace(path, &named);
        } else {
            for after in [":", " on "] {
                line = line.replace(
                    &format!("cannot trust {}{after}", f.path),
                    &format!("cannot trust {named}{after}"),
                );
            }
        }
    }
    line
}

fn project(world: &World, p: &model::Project) -> Project {
    let address = |id: &ProjectId| world.addresses.get(id).cloned().unwrap_or_default();
    let own = address(&p.id);
    Project {
        id: p.id.clone(),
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

fn issue(world: &World, i: &model::Issue) -> Issue {
    Issue {
        id: i.id.to_string(),
        title: i.title.clone(),
        stage: i.stage.into(),
        stage_text: text::issue_stage(world, i),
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
        agents: world
            .agents
            .values()
            .filter(|a| a.issue.as_ref() == Some(&i.id))
            .map(|a| a.id.clone())
            .collect(),
        updated_ms: world.updated.at(&i.id),
        moves: world.moves_of(i),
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
        waits: world.waits(i),
        notes: world
            .notes_on(&i.id)
            .into_iter()
            .map(NoteLine::of)
            .collect(),
        used: crate::used::by_role(world, &i.id),
        messages: i.messages.iter().map(MessageLine::of).collect(),
    }
}

fn agent(world: &World, a: &model::Agent) -> Agent {
    Agent {
        id: a.id.clone(),
        group: a.group.clone(),
        role: a.role.name().into(),
        issue: a.issue.as_ref().map(ToString::to_string),
        machine: a.machine.clone(),
        folder: a.folder.clone(),
        state: (&a.state).into(),
        state_text: without_paths(world, &text::agent_state(&a.state)),
        started: a.started,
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

    /// When the errored agent's limit resets.
    const RESETS_MS: u64 = 1_795_784_700_123;

    #[test]
    fn a_group_shows_the_stages_it_does_and_an_issue_why_no_group_moves_it_on() {
        let w = crate::text::stages::split();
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
                .and_then(|i| i.waits.clone())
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
        // A view from a daemon that sends neither still parses.
        let mut json = serde_json::to_value(&view).expect("serializes");
        for g in json["groups"].as_array_mut().expect("groups") {
            g.as_object_mut().expect("a group").remove("does");
        }
        for i in json["issues"].as_array_mut().expect("issues") {
            i.as_object_mut().expect("an issue").remove("waits");
        }
        let older: View = serde_json::from_value(json).expect("parses");
        assert!(older.groups.iter().all(|g| g.does.is_empty()));
        assert!(older.issues.iter().all(|i| i.waits.is_none()));
    }
    /// The reset time another agent was last continued after.
    const CONTINUED_MS: u64 = 1_795_700_000_456;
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
            issue: IssueId::new(project, key),
            title: title.into(),
            milestone: Some(MilestoneId::new("The Clacks")),
            depends_on,
            order: key.parse().unwrap_or_default(),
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
                    resets_ms: Some(RESETS_MS),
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
    /// minute after the one before. `watch`'s tracker lists two open
    /// milestones, one with a due date.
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
            // A person stopped the idle refiner, so watch#2 starts no agent.
            Event::AgentStoppedByPerson {
                agent: AgentId::new("refiner-1"),
            },
            // author-2 finished a turn and started another; its new line in the
            // same turn leaves the time it went working alone.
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
        // Each issue is put where the view is to show it, whatever the loop did
        // with it on the way.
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
        // A person holds watch#3 to checks of their own, one with nothing named
        // to prove it.
        w.issues.get_mut(&watch("3")).expect("synced").person_checks = vec![
            model::Check::new(
                "the clock keeps time through the night",
                "comparing it with the Patrician's at dawn",
            ),
            model::Check::new("the key hangs by the door", ""),
        ];
        // Within one round the loop moves all of an issue's checks together, so
        // watch#5's four states are put in the world directly.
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
        // Round 2 kept the rope open, and the author replied to it with the ready
        // that started round 3.
        let reviewed = w.issues.get_mut(&watch("4")).expect("synced");
        reviewed.review_ok = true;
        reviewed.checks_ok = Some(false);
        reviewed.reviews = vec![
            model::Review {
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
            },
            model::Review {
                round: 2,
                reviewer: Some(AgentId::new("reviewer-3")),
                approve: false,
                points: vec!["the rope is frayed".into()],
                replies: vec!["a new rope is on order".into()],
                states: vec![PointState::Open],
                outcome: None,
                ran_as: None,
                tests: None,
            },
        ];
        // The addresses the tracker and code host give, put in after each batch.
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
        // One that left its group's milestones after it was taken.
        w.issues.get_mut(&watch("5")).expect("synced").milestone = None;
        w.agents
            .get_mut(&AgentId::new("author-2"))
            .expect("started")
            .continued = Some(CONTINUED_MS);
        // The latest readings of the live agents' sessions, put in after each
        // batch: author-2's runtime knows its model's window, reviewer-3's does
        // not, author-4's reports a cost, and the stopped refiner has none.
        let reading = |context_tokens, context_window, total_tokens, cost_cents| model::Reading {
            context_tokens,
            context_window,
            total_tokens,
            cost_cents,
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
        // The five-hour window hex's runtime last reported on pseudopolis.
        w.usage.insert(
            model::Account {
                runtime: "hex".into(),
                machine: MachineId::new("pseudopolis"),
                name: None,
            },
            [(
                300,
                crate::usage::Window {
                    window_mins: 300,
                    used: 42,
                    resets_ms: 1_795_784_700_000,
                    seen_ms: 1_795_002_000_000,
                    source: "lamp".into(),
                    identity: None,
                },
            )]
            .into(),
        );
        w
    }

    fn problems() -> BTreeMap<String, String> {
        [("tracker".to_string(), "the clacks are down".to_string())].into()
    }

    const SNAPSHOT: &str = include_str!("../tests/fixtures/view.json");

    #[test]
    fn the_view_as_json_is_the_snapshot() {
        let view = View::new(&world(), &problems());
        let json = serde_json::to_string_pretty(&view).expect("json") + "\n";
        assert_eq!(json, SNAPSHOT);
        assert_eq!(
            serde_json::from_str::<View>(&json).expect("a view"),
            view,
            "it reads back"
        );
    }

    #[test]
    fn the_view_counts_outcomes_per_role_and_agent() {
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
        // One is done: its counts still show.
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

    /// A host over the snapshot world after one batch, so its problems are the
    /// ones the daemon reports: among them a line for the blocked reviewer, naming
    /// its readers' folder, and one for the errored author, naming its work
    /// folder's path.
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

    #[test]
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
        // The two lines are still there, without the folder.
        assert_eq!(
            view.problems["blocked: reviewer-3"],
            "reviewer-3 is blocked: permission; the daemon cannot answer it"
        );
        assert_eq!(
            view.problems["errored: author-4"],
            "author-4 stopped on an error: usage limit reached; \
             the daemon sends continue after it resets"
        );
        let digests: Vec<String> = w
            .agents
            .values()
            .map(|a| a.secret_digest.clone().expect("every agent has one").0)
            .collect();
        assert_eq!(digests.len(), 5);
        // The reset time is sent once, with the account it limits, not with
        // the agent.
        let reset = w.agents[&AgentId::new("author-4")]
            .limit_reset()
            .expect("the errored agent has a reset time");
        assert_eq!(
            view.accounts
                .limits
                .iter()
                .map(|l| l.resets_ms)
                .collect::<Vec<_>>(),
            [reset]
        );
        assert_eq!(json.matches(&reset.to_string()).count(), 1, "{json}");
        // A plan's checks are in it; its settings are not.
        for line in ["the clock strikes thirteen", "listening at midnight"] {
            assert!(json.contains(line), "{line} is not in {json}");
        }
        let left_out = [
            CONTINUED_MS.to_string(),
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

    /// Views older daemons sent, each kept as it was then: from before
    /// milestones, checks and reviews (#130), from before each review point held
    /// its reply (#161), and from when the view took the rule for added fields
    /// (#156).
    const BEFORE_130: &str = include_str!("../tests/fixtures/view-before-130.json");
    const BEFORE_161: &str = include_str!("../tests/fixtures/view-before-161.json");
    const AT_156: &str = include_str!("../tests/fixtures/view-156.json");

    /// `json` as the current view.
    fn parsed(json: impl ToString) -> View {
        serde_json::from_str(&json.to_string()).expect("a view")
    }

    #[test]
    fn every_older_daemons_view_parses() {
        for old in [BEFORE_130, BEFORE_161, AT_156] {
            let view = parsed(old);
            assert!(!view.issues.is_empty(), "{old}");
            // A daemon from before the hold sends neither field: not held.
            assert_eq!((view.held, view.held_since), (false, None));
            // Nor, from before a person's stop, any of its fields: nothing stopped.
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
            // Nor, from before assign, who a person assigned or may assign.
            assert!(view.issues.iter().all(|i| i.assignable.is_empty()));
            assert!(view.agents.iter().all(|a| !a.assigned && !a.unassigned));
            // Nor, from before #225, any agent's line, time in state, series or
            // reading, nor the view's time.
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
    fn each_agent_shows_its_own_line_for_its_state_without_folder_paths() {
        let view = View::new(&world(), &BTreeMap::new());
        let line = |id: &str| agent_of(&view, id).activity.clone();
        assert_eq!(line("author-2").as_deref(), Some("winding the clock"));
        assert_eq!(line("reviewer-3").as_deref(), Some("permission"));
        assert_eq!(line("author-4").as_deref(), Some("usage limit reached"));
        assert_eq!(line("refiner-1"), None, "idle");
        // Ended on a done issue, so not open work.
        assert!(view.agents.iter().all(|a| a.id.0 != "author-5"));
        // A path in an agent's line is written as its folder's id, as in
        // `state_text`; an errored agent with no line has none.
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
                resets_ms: None,
            },
        );
        let view = View::new(&w, &BTreeMap::new());
        assert_eq!(
            agent_of(&view, "author-2").activity.as_deref(),
            Some("editing folder yard-1/clock.rs")
        );
        assert_eq!(agent_of(&view, "author-4").activity, None);
    }

    #[test]
    fn the_time_in_state_starts_when_the_state_word_changes_not_the_line() {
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

    #[test]
    fn a_minute_shows_the_state_that_most_needs_a_person_and_minutes_before_the_start_none() {
        // A start on a minute's edge, so each event's minute is plain.
        let zero: u64 = 1_800_000_000_000; // 30,000,000 whole minutes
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

    #[test]
    fn a_world_replayed_without_times_has_no_time_in_state_series_or_view_time_but_keeps_lines() {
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
                secret_digest: None,
                runtime: None,
                model: None,
                session_id: None,
            },
            Event::AgentChanged {
                agent: AgentId::new("reviewer-1"),
                state: working("ringing the bells"),
                lost: false,
            },
        ];
        let (w, _) = World::replay(&events);
        let view = View::new(&w, &BTreeMap::new());
        let a = agent_of(&view, "reviewer-1");
        assert_eq!(view.as_of_ms, None);
        assert_eq!(a.state_since_ms, None);
        assert!(a.recent.is_empty());
        assert_eq!(a.activity.as_deref(), Some("ringing the bells"));
    }

    #[test]
    fn the_readings_in_the_world_reach_the_view_and_an_agent_with_none_shows_none() {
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

    #[test]
    fn an_agents_session_id_comes_back_when_its_log_is_replayed() {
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
        // An older line has none.
        let old: Event = serde_json::from_str(
            r#"{"AgentStarted":{"agent":"author-9","group":"night-watch","role":"Author","issue":null,"machine":"pseudopolis","folder":null}}"#,
        )
        .expect("an older line reads");
        let (w, _) = World::replay(&[old]);
        assert_eq!(w.agents[&AgentId::new("author-9")].session_id, None);
    }

    #[test]
    fn a_view_from_before_130_parses() {
        let view = parsed(BEFORE_130);
        assert_eq!(view.milestones, []);
        assert!(
            view.issues
                .iter()
                .all(|i| i.checks.is_empty() && i.reviews.is_empty())
        );
    }

    #[test]
    fn a_view_from_before_161_keeps_each_points_text_and_reply() {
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

    #[test]
    fn a_view_without_one_of_130s_lists_parses_with_it_empty() {
        let without = |view: &str, key: &str| {
            let mut json = serde_json::from_str(view).expect("json");
            assert!(remove(&mut json, key) > 0, "no {key}");
            parsed(json)
        };
        // Only the view's own `milestones`: a group's has been sent since #119.
        let mut json: serde_json::Value = serde_json::from_str(SNAPSHOT).expect("json");
        json.as_object_mut()
            .and_then(|view| view.remove("milestones"))
            .expect("milestones");
        assert_eq!(parsed(json).milestones, []);
        let view = without(SNAPSHOT, "checks");
        assert!(view.issues.iter().all(|i| i.checks.is_empty()));
        let view = without(SNAPSHOT, "reviews");
        assert!(view.issues.iter().all(|i| i.reviews.is_empty()));
        // A daemon from before refine sends no person's checks.
        let view = without(SNAPSHOT, "person_checks");
        assert!(view.issues.iter().all(|i| i.person_checks.is_empty()));
        // Only a daemon from before #161 sends `replies`.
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

    #[test]
    fn a_word_this_build_lacks_parses_as_unknown() {
        fn word<T: serde::de::DeserializeOwned>() -> T {
            serde_json::from_str(r#""polishing""#).expect("a word")
        }
        assert_eq!(word::<StageWord>(), StageWord::Unknown);
        assert_eq!(word::<StateWord>(), StateWord::Unknown);
        assert_eq!(word::<VerdictWord>(), VerdictWord::Unknown);
        assert_eq!(word::<Cost>(), Cost::Unknown);
        assert_eq!(word::<Point>(), Point::Unknown);
        assert_eq!(word::<CheckState>(), CheckState::Unknown);
        assert_eq!(word::<PointState>(), PointState::Unknown);
    }

    #[test]
    fn a_view_with_an_unknown_stage_word_parses_with_unknown() {
        let mut json: serde_json::Value = serde_json::from_str(SNAPSHOT).expect("json");
        assert_eq!(json["issues"][0]["id"], "unseen#1");
        json["issues"][0]["stage"] = "polishing".into();
        let mut want = parsed(SNAPSHOT);
        want.issues[0].stage = StageWord::Unknown;
        assert_eq!(parsed(json), want);
    }

    #[test]
    fn no_issue_is_past_a_point_this_build_lacks() {
        let w = world();
        let done = &w.issues[&IssueId::new("watch", "6")];
        assert!(Point::Merge.passed(done));
        assert!(!Point::Unknown.passed(done));
    }

    #[test]
    fn each_issue_has_the_time_of_the_last_event_that_changed_it() {
        let events = [
            added("watch", "fake", "ankh-morpork/watch"),
            synced("watch", "1", "Count the spoons", vec![]),
            synced("watch", "2", "Light the lamps", vec![]),
            // Takes watch#1 for refining.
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
                secret_digest: None,
                runtime: Some(RUNTIME.into()),
                model: None,
                session_id: None,
            },
            // A state change that moves no stage changes no issue.
            Event::AgentChanged {
                agent: AgentId::new("refiner-1"),
                state: AgentState::Working {
                    doing: "counting".into(),
                },
                lost: false,
            },
            synced("watch", "2", "Light every lamp", vec![]),
            // The same again: nothing changes.
            synced("watch", "2", "Light every lamp", vec![]),
        ];
        let (w, _) =
            World::default().replay_at(events.iter().enumerate().map(|(n, e)| (minute(n), e)));
        let view = View::new(&w, &BTreeMap::new());
        assert_eq!(issue_of(&view, "watch#1").updated_ms, Some(minute(3)));
        assert_eq!(issue_of(&view, "watch#2").updated_ms, Some(minute(6)));
        // A world replayed without times has none.
        let (w, _) = World::replay(&events);
        let view = View::new(&w, &BTreeMap::new());
        assert!(view.issues.iter().all(|i| i.updated_ms.is_none()));
    }

    #[test]
    fn an_agent_shows_the_runtime_and_model_it_was_started_with() {
        let mut w = world();
        // A person changes the model while the author runs: it still runs its own.
        w.apply(&Event::SettingSet {
            scope: Scope::Project(ProjectId::new("watch")),
            role: None,
            key: "model".into(),
            value: Value::Text("octavo".into()),
            by: "person".into(),
        });
        // An agent from an older log, whose start names neither.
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

    #[test]
    fn a_milestone_counts_its_issues_and_shows_the_due_date_its_tracker_gives() {
        let mut w = world();
        let of = |view: &View, project: &str, id: &str| {
            view.milestones
                .iter()
                .find(|m| m.project.0 == project && m.id.0 == id)
                .map(|m| (m.done, m.total, m.due.clone()))
        };
        let view = View::new(&w, &BTreeMap::new());
        // watch#1 to #7 but #5, which left it; #6 and #7 are done.
        assert_eq!(
            of(&view, "watch", "The Clacks"),
            Some((2, 6, Some("2026-12-12".into())))
        );
        // Listed open with no due date, and no issue in it yet.
        assert_eq!(of(&view, "watch", "Snuff"), Some((0, 0, None)));
        // Named by an issue; unseen's tracker has not listed it.
        assert_eq!(of(&view, "unseen", "The Clacks"), Some((0, 1, None)));
        // Closed in the tracker: its issues still name it, and it has no due date.
        w.apply(&Event::MilestoneSynced {
            project: ProjectId::new("watch"),
            milestone: MilestoneId::new("The Clacks"),
            due: None,
            open: false,
        });
        let view = View::new(&w, &BTreeMap::new());
        assert_eq!(of(&view, "watch", "The Clacks"), Some((2, 6, None)));
        assert_eq!(view.milestones.len(), 3);
    }

    #[test]
    fn a_ruling_has_its_cost_to_undo_and_its_point_at_the_merge() {
        let mut w = world();
        let of = |view: &View, id: u64| {
            let d = view.decisions.iter().find(|d| d.id == id).expect("listed");
            (d.cost, d.point.clone().map(|p| (p.at, p.passed)))
        };
        let view = View::new(&w, &BTreeMap::new());
        // An approval of watch#4, still in review.
        assert_eq!(
            of(&view, 3),
            (Some(Cost::High), Some((Point::Merge, false)))
        );
        // A send-back on watch#6, which is done.
        assert_eq!(of(&view, 4), (Some(Cost::Low), Some((Point::Merge, true))));
        // A choice has its own, on watch#3, which is being worked on.
        assert_eq!(of(&view, 1), (Some(Cost::Low), Some((Point::Merge, false))));
        w.issues
            .get_mut(&IssueId::new("watch", "4"))
            .expect("synced")
            .stage = Stage::Done;
        let view = View::new(&w, &BTreeMap::new());
        assert_eq!(of(&view, 3), (Some(Cost::High), Some((Point::Merge, true))));
        // A ruling from an older log has neither.
        let old: Event = serde_json::from_str(
            r#"{"DecisionMade":{"decision":{"id":9,"issue":{"project":"watch","key":"3"},"by":"arbiter-6","kind":{"Ruling":{"approve":true}},"question":"Does watch#3 merge?","options":["merge","fix first"],"chosen":0,"reason":"it rings true","overturned_to":null}}}"#,
        )
        .expect("an older line reads");
        w.apply(&old);
        let view = View::new(&w, &BTreeMap::new());
        assert_eq!(of(&view, 9), (None, None));
    }

    #[test]
    fn a_recorded_choice_has_its_cost_and_its_point_passed_after_the_merge() {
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

    #[test]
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
        // No part gave unseen's.
        let unseen = &view
            .projects
            .iter()
            .find(|p| p.id.0 == "unseen")
            .expect("unseen");
        assert_eq!((&unseen.issues_url, &unseen.code_url), (&None, &None));
    }

    #[test]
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
        // No plan yet.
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

    #[test]
    fn a_point_shows_the_authors_reply_and_whether_the_next_round_resolved_it() {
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
        // Round 2 keeps the rope open and raises nothing new.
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
                // The kept point is open until round 3 judges it, and has no reply
                // until the author's next ready.
                round(2, vec![point("the rope is frayed", None, PointState::Open)]),
            ]
        );
    }

    #[test]
    fn an_older_log_gives_no_check_or_point_a_state_and_no_point_a_reply() {
        let mut w = to_the_first_ready(true);
        for line in [
            r#"{"PullRequestReady":{"issue":{"project":"watch","key":"4"},"pull":"41"}}"#,
            r#"{"ReviewFinished":{"issue":{"project":"watch","key":"4"},"round":1,"verdict":{"Block":{"points":["the bell is cracked","the rope is frayed"]}}}}"#,
            r#"{"PullRequestReady":{"issue":{"project":"watch","key":"4"},"pull":"41"}}"#,
            // A send-back gives a state to no check that had none.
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
        // The view writes null for each, and no word stands in for it.
        let json = serde_json::to_value(i).expect("json");
        assert_eq!(json["checks"][0]["state"], serde_json::Value::Null);
        for field in ["reply", "state"] {
            assert_eq!(
                json["reviews"][0]["points"][1][field],
                serde_json::Value::Null
            );
        }
    }

    #[test]
    fn a_folders_path_in_a_parts_line_or_an_agents_is_written_as_the_folders_id() {
        let mut w = world();
        // A bare name, as a folder's path may be, and a folder inside another.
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

    #[test]
    fn a_folders_path_in_a_review_point_reply_or_check_is_written_as_the_folders_id() {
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
        // The world keeps both as written: the author needs the path to find the
        // line.
        let kept = &w.issues[&watch4].reviews[0];
        assert_eq!((&kept.points, &kept.replies), (&vec![point], &vec![reply]));
    }

    #[test]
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
        // The host lists it until its next batch.
        assert!(host.problems().contains_key("blocked: reviewer-3"));
        let view = View::new(host.world(), host.problems());
        assert!(!view.problems.contains_key("blocked: reviewer-3"));
        assert!(view.problems.contains_key("errored: author-4"));
    }

    #[test]
    fn each_project_says_how_many_of_its_own_issues_are_done() {
        let (w, problems) = (world(), problems());
        let view = View::new(&w, &problems);
        let done: Vec<(String, usize)> = view
            .projects
            .iter()
            .map(|p| (p.id.to_string(), p.done))
            .collect();
        // The world's two done issues are counted once, each under its own project.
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
    fn the_text_form_and_the_view_name_the_same_open_issues_and_agents() {
        let (w, problems) = (world(), problems());
        let view = View::new(&w, &problems);
        let text = text::text(&w, &problems);
        // The lines of the section under `head`, without their indent.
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

    #[test]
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
                resets_ms: None,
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

    #[test]
    fn an_areas_issue_lists_its_pull_requests_in_merge_order() {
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
        // `ui` merges before `api`, though `api` sorts first.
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
        // Its projects keep no tracker of their own.
        for p in &view.projects {
            assert_eq!(p.tracker_name, None);
            assert_eq!(p.area.as_ref().map(|a| a.name.as_str()), Some("The Guild"));
        }
    }
    #[test]
    fn an_issues_ended_agents_show_their_tokens_and_cost_by_role_with_runtime_and_model() {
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
