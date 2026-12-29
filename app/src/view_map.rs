//! Plumbing: the daemon's [`View`] mapped into the Project page's [`ProjectView`] by plain
//! functions of the view and the clock, and the page told what the daemon's last answer was. A
//! field the view has no data for is left empty. It draws nothing.

use std::collections::HashMap;
use std::path::Path;

use gpui::SharedString;
use temet_work_view::View;
use temet_work_view::attention::AttentionKind;
use temet_work_view::disk;
use temet_work_view::follow::{Item, Mirror};
use temet_work_view::ids::ProjectId;
use temet_work_view::milestone_run::MilestoneRun;
use temet_work_view::model::{CheckState, Cost, Point};
use temet_work_view::view::{
    Agent, Decision, Group, Issue, MachineLine, Milestone as ViewMilestone, ProjectStage,
    StageKind, StageLook, StageRowState, StageWord, StateWord, StatusWord, WaitKind,
};

use crate::components::labels::icon::IconName;
use crate::components::labels::stage_square::SquareLook;
use crate::components::labels::stage_tag::{Stage, stage_icon};
use crate::components::labels::status_tag::Status;
use crate::components::lists::issue_line::{LineSquare, loop_squares};
use crate::components::lists::work_line::WorkFacts;
use crate::components::nav::agent_row::{ContextFill, Minute, SharedFolder, Used};
use crate::components::nav::project_colour::ProjectColour;
use crate::composites::board::stage_board::{BoardColumn, BoardIssue, BoardLane};
use crate::composites::daemon::problem_list::{Problem, Scope, Target};
use crate::composites::daemon::status_items::{StatusData, Tracker};
use crate::composites::daemon::world_line::WorldFacts;
use crate::composites::decisions::decision_row::{
    Decision as RowDecision, DecisionOption, UndoCost,
};
use crate::composites::issues::check_list::PlanCheck;
use crate::composites::issues::issue_actions::IssueActionsAgent;
use crate::composites::issues::issue_card::IssueCardAgent;
use crate::composites::issues::issue_pane::{IssueDecision, IssuePlan, IssuePullRequest};
use crate::composites::issues::issue_table::IssueSummary;
use crate::composites::issues::refine_dialog::RefineCheck;
use crate::composites::navigation::group_list::{GroupListAgent, GroupListGroup};
use crate::composites::navigation::page_header::PageFact;
use crate::composites::navigation::side_nav::{
    self, SideNavAgent, SideNavArea, SideNavGroup, SideNavProject,
};
use crate::composites::projects::project_card::{
    ProjectCardFacts, ProjectCardIssue, ProjectCardMilestone,
};
use crate::composites::projects::project_work::ProjectWorkFacts;
use crate::daemon::{Daemon, Problem as DaemonProblem, Recovery};
use crate::diagnosis;
use crate::list_state::{IssueStatus, StatusFacts, status_of};
use crate::pages::project::{
    AllView, DaemonView, FactValue, IssueDetail, IssueFact, Milestone, Notice, OpenIssues, Project,
    ProjectView,
};
use crate::problem_key::{self, StageFailure, Subject};
use crate::theme::values::Rgba;

fn s(text: impl Into<String>) -> SharedString {
    SharedString::from(text.into())
}

/// The page's stage for the view's: each of the daemon's nine words is its own stage. A word
/// this build lacks, from a newer daemon, reads as new, the first stage.
pub fn stage(word: StageWord) -> Stage {
    match word {
        StageWord::New | StageWord::Unknown => Stage::New,
        StageWord::Refining => Stage::Refining,
        StageWord::Ready => Stage::Ready,
        StageWord::Working => Stage::Working,
        StageWord::InReview => Stage::InReview,
        StageWord::Fixing => Stage::Fixing,
        StageWord::Arbitration => Stage::WithArbiter,
        StageWord::Merging => Stage::Merging,
        StageWord::Done => Stage::Done,
    }
}

/// The status an agent's state is drawn as. An ended agent is not listed, so it has none.
pub fn agent_status(state: StateWord) -> Option<Status> {
    match state {
        StateWord::Working => Some(Status::Running),
        StateWord::Idle => Some(Status::Idle),
        StateWord::Blocked => Some(Status::Blocked),
        StateWord::Errored => Some(Status::Failed),
        StateWord::Unknown => Some(Status::Unknown),
        StateWord::Ended => None,
    }
}

/// The status a list draws `a` with: its state's, where one on no issue counts as idle unless it
/// needs a person or its state is not known.
fn listed_status(a: &Agent) -> Status {
    let status = agent_status(a.state).unwrap_or(Status::Idle);
    match (&a.issue, status) {
        (None, Status::Running) => Status::Idle,
        _ => status,
    }
}

/// `view` once its daemon has stopped: nothing says what its agents do now, so no agent and no
/// issue is shown at work.
fn stopped(view: &View) -> View {
    let mut view = view.clone();
    for agent in &mut view.agents {
        if agent.state != StateWord::Ended {
            agent.state = StateWord::Unknown;
            agent.state_since_ms = None;
            agent.activity = None;
        }
    }
    for machine in &mut view.machines {
        machine.reached = false;
    }
    for issue in &mut view.issues {
        if issue.status == StatusWord::Busy {
            issue.status = StatusWord::Waiting;
        }
        for stage in &mut issue.stages {
            if stage.look == StageLook::Working {
                stage.look = StageLook::Waiting;
            }
        }
    }
    view
}

/// A check's status; none when the log has none or holds a word this build lacks.
pub fn check_status(state: Option<CheckState>) -> Option<Status> {
    match state? {
        CheckState::Passed => Some(Status::Passed),
        CheckState::Running => Some(Status::Running),
        CheckState::Waiting => Some(Status::Waiting),
        CheckState::Failed => Some(Status::Failed),
        CheckState::Unknown => None,
    }
}

/// The cost to undo as the decision row draws it; none for a ruling from an older log.
pub fn undo_cost(cost: Option<Cost>) -> Option<UndoCost> {
    match cost? {
        Cost::High => Some(UndoCost::High),
        Cost::Medium => Some(UndoCost::Medium),
        Cost::Low => Some(UndoCost::Low),
        Cost::Unknown => None,
    }
}

/// The key of an issue id (`project#key`): what follows the `#`, such as its number in its
/// tracker.
fn number(id: &str) -> &str {
    id.split_once('#').map_or(id, |(_, key)| key)
}

/// The project of an issue id.
fn project_of(id: &str) -> &str {
    id.split_once('#').map_or("", |(project, _)| project)
}

/// Whose pages list the problem `key` of `view`: the one listed project or area that what it
/// names belongs to, else [`Scope::Unplaced`].
pub fn problem_scope(view: &View, key: &str) -> Scope {
    let named = match problem_key::subject(key) {
        Subject::Machine => return Scope::Machine,
        Subject::Other => None,
        Subject::Issue(id) => problem_key::project_of(id),
        Subject::Project(id) => Some(id),
        Subject::Agent(id) => view
            .agents
            .iter()
            .find(|a| a.id.0 == id)
            .and_then(|a| problem_key::project_of(a.issue.as_deref()?)),
        Subject::Pull { host, repo } => {
            let at = format!("{host}/{repo}");
            let mut on = view
                .projects
                .iter()
                .filter(|p| p.code_url.as_deref().is_some_and(|url| address(url) == at));
            match (on.next(), on.next()) {
                (Some(p), None) => Some(p.id.0.as_str()),
                _ => None,
            }
        }
    };
    named
        .filter(|id| {
            let is = |p: &ProjectId| p.0 == *id;
            view.projects
                .iter()
                .any(|p| is(&p.id) || p.area.as_ref().is_some_and(|a| is(&a.id)))
        })
        .map_or(Scope::Unplaced, |id| Scope::Project(s(id)))
}

/// What the problem `key` of `view` is about that the window can open: the issue it names, or the
/// one the agent it names is on, in a listed project, else the one listed project it names.
pub fn problem_target(view: &View, key: &str) -> Option<Target> {
    let listed = |id: &str| view.projects.iter().any(|p| p.id.0 == id);
    let issue = |id: &str| {
        let project = problem_key::project_of(id).filter(|project| listed(project))?;
        Some(Target::Issue {
            project: s(project),
            id: s(id),
        })
    };
    match problem_key::subject(key) {
        Subject::Issue(id) => issue(id),
        Subject::Agent(id) => {
            let agent = view.agents.iter().find(|a| a.id.0 == id)?;
            issue(agent.issue.as_deref()?)
        }
        Subject::Project(_) | Subject::Pull { .. } => match problem_scope(view, key) {
            Scope::Project(id) if listed(&id) => Some(Target::Project(id)),
            _ => None,
        },
        Subject::Other | Subject::Machine => None,
    }
}

/// The open issues `mirror` holds, and the projects of which it holds every one.
pub fn open_issues(mirror: &Mirror) -> OpenIssues {
    let mut open = OpenIssues::default();
    let mut held: HashMap<&str, usize> = HashMap::new();
    for item in mirror.items.values() {
        match item {
            Item::Issue(line) => {
                open.issues.insert(s(line.issue.id.clone()));
                *held.entry(project_of(&line.issue.id)).or_default() += 1;
            }
            Item::Project(p) => open
                .issues
                .extend(p.at_work.iter().map(|i| s(i.id.clone()))),
            _ => {}
        }
    }
    for item in mirror.items.values() {
        if let Item::Project(p) = item {
            let id = p.project.id.0.as_str();
            let count: usize = p.stages.iter().map(|stage| stage.issues).sum();
            if held.get(id).copied().unwrap_or_default() >= count {
                open.whole.insert(s(id));
            }
        }
    }
    open
}

/// What the daemon reports wrong in `view`, on every project.
fn problems(view: &View) -> Vec<Problem> {
    view.problems
        .iter()
        .map(|(name, text)| Problem {
            name: s(name.clone()),
            text: s(text.clone()),
            scope: problem_scope(view, name),
            target: problem_target(view, name),
            report: 0,
        })
        .collect()
}

/// "2026-12-12" as "12 Dec"; a date in another form is kept as it is.
pub fn due(date: &str) -> SharedString {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let parts: Vec<&str> = date.split('-').collect();
    if let [_, month, day] = parts[..]
        && let (Ok(month), Ok(day)) = (month.parse::<usize>(), day.parse::<u32>())
        && (1..=12).contains(&month)
    {
        return s(format!("{day} {}", MONTHS[month - 1]));
    }
    s(date)
}

/// How long ago `then_ms` was at `now_ms`, such as "4 min ago"; "just now" under a minute and for
/// a time ahead of the clock.
pub fn ago(now_ms: u64, then_ms: u64) -> SharedString {
    let minutes = now_ms.saturating_sub(then_ms) / 60_000;
    s(match minutes {
        0 => "just now".to_string(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", minutes / 60),
        _ => format!("{} d ago", minutes / 1440),
    })
}

/// How long an agent has been in its state at `now_ms`, since `since_ms`: "14m" under an hour,
/// "2h" under a day, then "3d"; "0m" under a minute and for a time ahead of the clock.
pub fn in_state(now_ms: u64, since_ms: u64) -> SharedString {
    let minutes = now_ms.saturating_sub(since_ms) / 60_000;
    s(match minutes {
        0..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    })
}

/// The minute a time falls in, counted from 1970.
fn minute_of(ms: u64) -> u64 {
    ms / 60_000
}

/// An agent's series of the last 30 minutes moved on to the clock: with `now_ms` k whole minutes
/// past the minute of `as_of_ms`, the first k entries drop and k of the agent's state now join the
/// end. A clock at or behind the view's time, no time or an empty series changes nothing.
pub fn move_series(
    recent: &[Option<StateWord>],
    state: StateWord,
    as_of_ms: Option<u64>,
    now_ms: u64,
) -> Vec<Option<StateWord>> {
    let Some(as_of) = as_of_ms else {
        return recent.to_vec();
    };
    let k = minute_of(now_ms).saturating_sub(minute_of(as_of));
    if recent.is_empty() || k == 0 {
        return recent.to_vec();
    }
    let k = usize::try_from(k).unwrap_or(usize::MAX).min(recent.len());
    recent[k..]
        .iter()
        .copied()
        .chain(std::iter::repeat_n(Some(state), k))
        .collect()
}

/// A minute's state as the row draws it; a word this build lacks draws as an empty minute.
fn minute(word: StateWord) -> Option<Minute> {
    match word {
        StateWord::Working => Some(Minute::Working),
        StateWord::Idle => Some(Minute::Idle),
        StateWord::Blocked => Some(Minute::Blocked),
        StateWord::Errored => Some(Minute::Errored),
        StateWord::Ended => Some(Minute::Ended),
        StateWord::Unknown => None,
    }
}

/// The folder `agent` works in, and how many live agents of the view work in it, itself counted:
/// none for an agent with no folder, and none when it is alone there. An ended agent is not
/// counted.
pub fn shared_folder(view: &View, agent: &Agent) -> Option<SharedFolder> {
    let folder = agent.folder.as_ref()?;
    let agents = running(view)
        .filter(|a| a.folder.as_ref() == Some(folder))
        .count();
    (agents >= 2).then(|| SharedFolder {
        folder: s(folder.0.clone()),
        agents,
    })
}

/// An agent as the Agents view lists it: its name and issue, model, state and time in it, its
/// own line, its context and usage as last read, its series moved on to the clock, and the folder
/// it shares.
pub fn list_agent(view: &View, a: &Agent, now_ms: u64) -> GroupListAgent {
    let status = listed_status(a);
    GroupListAgent {
        id: s(a.id.0.clone()),
        name: s(a.id.0.clone()),
        on: a.issue.clone().map(SharedString::from),
        machine: None,
        model: a.model.clone().map(SharedString::from),
        status,
        ended: a.state == StateWord::Ended,
        since: a.state_since_ms.map(|since| in_state(now_ms, since)),
        since_at: a.state_since_ms.map(clock),
        stage: agent_stage(view, a),
        activity: a.activity.clone().map(SharedString::from),
        context: a.context.map(|c| ContextFill {
            tokens: c.tokens,
            window: c.window,
        }),
        usage: a.usage.map(|u| Used {
            tokens: u.tokens,
            cost_cents: u.cost_cents,
        }),
        series: move_series(&a.recent, a.state, view.as_of_ms, now_ms)
            .into_iter()
            .map(|word| word.and_then(minute))
            .collect(),
        shared: (a.state != StateWord::Ended)
            .then(|| shared_folder(view, a))
            .flatten(),
        stopped: a.stopped_by_person,
    }
}

/// The Agents view: the groups that work on `project`, each with one row per live agent on one
/// of the project's issues or on none, then the last [`ENDED_LISTED`] to end on its issues.
pub fn agent_groups(view: &View, project: &ProjectId, now_ms: u64) -> Vec<GroupListGroup> {
    groups_of(view, project)
        .into_iter()
        .map(|g| {
            let on_project = |a: &&Agent| {
                a.group == g.id
                    && a.issue
                        .as_deref()
                        .is_some_and(|i| project_of(i) == project.0)
            };
            let (ended, more) = ended(view.agents.iter().filter(on_project), |a| {
                list_agent(view, a, now_ms)
            });
            GroupListGroup {
                id: s(g.id.0.clone()),
                name: s(g.name.clone()),
                note: milestones_note(g),
                agents: running(view)
                    .filter(|a| a.group == g.id)
                    .filter(|a| {
                        a.issue
                            .as_deref()
                            .is_none_or(|issue| project_of(issue) == project.0)
                    })
                    .map(|a| list_agent(view, a, now_ms))
                    .chain(ended)
                    .collect(),
                empty: None,
                more,
            }
        })
        .collect()
}

/// The last [`ENDED_LISTED`] of `agents` to end, the latest first, each as `row` draws it, and a
/// line that counts the rest.
fn ended<'a>(
    agents: impl Iterator<Item = &'a Agent>,
    row: impl Fn(&Agent) -> GroupListAgent,
) -> (Vec<GroupListAgent>, Option<SharedString>) {
    let mut ended: Vec<&Agent> = agents.filter(|a| a.state == StateWord::Ended).collect();
    ended.sort_by_key(|a| std::cmp::Reverse((a.state_since_ms, a.started)));
    let more = ended.len().saturating_sub(ENDED_LISTED);
    let listed = ended.into_iter().take(ENDED_LISTED).map(row).collect();
    (listed, (more > 0).then(|| s(format!("{more} more ended"))))
}

/// Whether the daemon reaches a machine: "reached", "not reached since 14:02", or "no answer yet".
pub fn machine_reach(m: &MachineLine) -> String {
    match (m.reached, m.answered_ms) {
        (true, _) => "reached".into(),
        (false, Some(at)) => format!("not reached since {}", clock(at)),
        _ => "no answer yet".into(),
    }
}

/// What a machine short of disk space holds back, as labels and values: the limit it is below, what
/// still starts there and the issues waiting. Empty while it has room.
pub fn machine_disk(m: &MachineLine) -> Vec<(&'static str, String)> {
    let (Some(hold), Some(free_min)) = (m.disk_hold, m.disk_limit_gb) else {
        return Vec::new();
    };
    let (key, gb) = disk::Limits::new(free_min, m.disk_stop_gb).behind(hold);
    let mut rows = vec![
        ("Below", format!("{key}, {gb} GB")),
        ("Starts", hold.starts().to_string()),
    ];
    if !m.disk_waiting.is_empty() {
        rows.push(("Waiting", disk::named(&m.disk_waiting)));
    }
    rows
}

/// How many ended agents of a machine, or of a group on a project, are listed; the rest are counted.
pub const ENDED_LISTED: usize = 5;

/// Every agent under its machine, for the Agents page: the view's machines in its order, then any
/// that only an agent names. On a machine, the agents that need a person come first, then those
/// working, the idle, and the last [`ENDED_LISTED`] to end, the latest first.
pub fn all_agents(view: &View, now_ms: u64) -> Vec<GroupListGroup> {
    let mut machines: Vec<(&str, String)> = view
        .machines
        .iter()
        .map(|m| (m.name.0.as_str(), machine_reach(m)))
        .collect();
    for a in &view.agents {
        if !machines.iter().any(|(name, _)| *name == a.machine.0) {
            machines.push((&a.machine.0, "no answer yet".into()));
        }
    }
    let row = |a: &Agent| GroupListAgent {
        machine: Some(s(a.machine.0.clone())),
        ..list_agent(view, a, now_ms)
    };
    machines
        .into_iter()
        .map(|(name, reach)| {
            let here = || view.agents.iter().filter(|a| a.machine.0 == name);
            let mut agents: Vec<GroupListAgent> = here()
                .filter(|a| a.state != StateWord::Ended)
                .map(row)
                .collect();
            agents.sort_by_key(|a| match a.status {
                Status::Blocked | Status::Failed => 0u8,
                Status::Running => 1,
                _ => 2,
            });
            let (ended, more) = ended(here(), row);
            agents.extend(ended);
            GroupListGroup {
                id: s(format!("machine-{name}")),
                name: s(name),
                note: Some(s(reach)),
                agents,
                empty: None,
                more,
            }
        })
        .collect()
}

/// The milestones a group takes, as the muted note after its name; none when it takes every one.
fn milestones_note(g: &Group) -> Option<SharedString> {
    (!g.milestones.is_empty()).then(|| {
        s(g.milestones
            .iter()
            .map(|m| m.0.as_str())
            .collect::<Vec<_>>()
            .join(", "))
    })
}

/// An address without its scheme, as the page header shows it.
fn address(url: &str) -> SharedString {
    s(url.split_once("://").map_or(url, |(_, rest)| rest))
}

/// The host of an address, such as github.com.
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split('/').next().unwrap_or(rest)
}

/// Where a project's issues are, as the page header says it: the tracker and the tracker's name
/// for the project ("GitHub grand-trunk/clacks"), else the address.
fn tracker_fact(url: &str, name: Option<&str>) -> SharedString {
    let tracker = match host(url) {
        "github.com" => "GitHub",
        "gitlab.com" => "GitLab",
        other => other,
    };
    match name {
        Some(name) => s(format!("{tracker} {name}")),
        None => address(url),
    }
}

/// The option a decision took.
fn decision_took(d: &Decision) -> SharedString {
    d.options
        .get(d.chosen.wrapping_sub(1))
        .map_or_else(|| s(d.question.clone()), |option| s(option.clone()))
}

/// The point after which overturning a decision costs more, while its issue is not past it.
fn overturn_before(d: &Decision) -> Option<SharedString> {
    match &d.point {
        Some(point) if !point.passed && point.at == Point::Merge => Some(s("merge")),
        _ => None,
    }
}

/// A decision as the issue's pane draws it: its question as the title, the option taken, the
/// others numbered from 1 as the daemon counts them with the taken one left out, why, and once
/// overturned, what it was switched to and why. Who decided is the agent's id.
pub fn pane_decision(d: &Decision) -> RowDecision {
    let options = d
        .options
        .iter()
        .enumerate()
        .filter(|(n, _)| n + 1 != d.chosen)
        .map(|(n, label)| DecisionOption {
            id: s((n + 1).to_string()),
            label: s(label.clone()),
        })
        .collect();
    let overturned_to = d.overturned_to.map(|option| {
        d.options
            .get(option.wrapping_sub(1))
            .map_or_else(|| s(option.to_string()), |o| s(o.clone()))
    });
    RowDecision {
        question: Some(s(d.question.clone())),
        took: decision_took(d),
        by: s(d.by.0.clone()),
        issue: None,
        at: None,
        cost: undo_cost(d.cost),
        weighed: Vec::new(),
        why: (!d.reason.is_empty()).then(|| s(d.reason.clone())),
        options,
        overturn_before: overturn_before(d),
        overturned: d.overturned_to.map(|_| s("Overturned")),
        overturned_to,
        overturn_reason: (d.overturned_to.is_some() && !d.overturn_reason.is_empty())
            .then(|| s(d.overturn_reason.clone())),
    }
}

/// A decision as a pane lists it, with no overturn begun.
fn issue_decision(d: &Decision) -> IssueDecision {
    IssueDecision {
        id: s(d.id.to_string()),
        decision: pane_decision(d),
        draft: None,
        pending: false,
        error: None,
    }
}

/// The rank of a cost, the costliest first, a ruling with no cost last.
fn rank(cost: Option<UndoCost>) -> u8 {
    match cost {
        Some(UndoCost::High) => 0,
        Some(UndoCost::Medium) => 1,
        Some(UndoCost::Low) => 2,
        None => 3,
    }
}

/// The decisions that wait on a person, oldest first: those an agent marked high to undo, not
/// overturned and not yet past the point where the loop acts on an overturn. `view` is a
/// [`Mirror`]'s, which has those of open issues alone and not always the issue itself.
pub fn waiting(view: &View) -> Vec<&Decision> {
    let mut waiting: Vec<&Decision> = view
        .decisions
        .iter()
        .filter(|d| undo_cost(d.cost) == Some(UndoCost::High))
        .filter(|d| d.overturned_to.is_none())
        .filter(|d| d.point.as_ref().is_none_or(|p| !p.passed))
        .collect();
    waiting.sort_by_key(|d| d.id);
    waiting
}

/// Whether a person can still overturn a decision: it is not overturned, and the point after
/// which overturning it costs more has not passed, whatever its cost. A card's "N decisions", a
/// closed lane's count and the pane's Decisions all count these.
pub fn is_open(d: &Decision) -> bool {
    d.overturned_to.is_none() && d.point.as_ref().is_none_or(|p| !p.passed)
}

/// How many of each issue's decisions are open, by the issue's id.
pub fn open_decisions(view: &View) -> HashMap<&str, usize> {
    let mut open = HashMap::new();
    for d in view.decisions.iter().filter(|d| is_open(d)) {
        *open.entry(d.issue.as_str()).or_default() += 1;
    }
    open
}

/// How many decisions each issue has, by its id: those not overturned, and those a person can
/// still overturn.
pub type Counts = HashMap<String, (usize, usize)>;

/// [`Counts`] worked out from the decisions a view lists.
pub fn counts_of(view: &View) -> Counts {
    let mut counts = Counts::new();
    for d in &view.decisions {
        let entry = counts.entry(d.issue.clone()).or_default();
        entry.0 += usize::from(d.overturned_to.is_none());
        entry.1 += usize::from(is_open(d));
    }
    counts
}

/// The left column's projects, in their areas or at the top level, each with its groups and their
/// agents, and the count of its decisions that wait on a person, but for the project on screen.
fn projects(
    view: &View,
    shown: &ProjectId,
    now_ms: u64,
) -> (Vec<SideNavArea>, Vec<SideNavProject>) {
    let waiting = waiting(view);
    let mut areas: Vec<SideNavArea> = Vec::new();
    let mut loose = Vec::new();
    for project in &view.projects {
        let item = SideNavProject {
            id: s(project.id.0.clone()),
            name: s(project.id.0.clone()),
            icon: None,
            colour: None,
            waiting: if &project.id == shown {
                0
            } else {
                waiting
                    .iter()
                    .filter(|d| project_of(&d.issue) == project.id.0)
                    .count()
            },
            paused: project.paused_since.is_some(),
            groups: nav_groups(view, &project.id, now_ms),
        };
        let Some(area) = &project.area else {
            loose.push(item);
            continue;
        };
        match areas.iter_mut().find(|a| a.id.as_ref() == area.id.0) {
            Some(known) => known.projects.push(item),
            None => areas.push(SideNavArea {
                id: s(area.id.0.clone()),
                name: s(area.name.clone()),
                projects: vec![item],
            }),
        }
    }
    (areas, loose)
}

/// Puts `cards` in SideNav's order, the projects of `areas` first and then `loose`, each with the
/// area, colour and tile SideNav gives its project. A card SideNav has no project for is left out.
pub fn place_cards(
    cards: &[ProjectCardFacts],
    areas: &[SideNavArea],
    loose: &[SideNavProject],
) -> Vec<ProjectCardFacts> {
    let placed: Vec<(Option<&SharedString>, &SideNavProject)> = areas
        .iter()
        .flat_map(|a| a.projects.iter().map(move |p| (Some(&a.id), p)))
        .chain(loose.iter().map(|p| (None, p)))
        .collect();
    let colours = side_nav::colours(areas, loose);
    let names: Vec<_> = placed
        .iter()
        .map(|(_, p)| (p.id.clone(), p.name.clone()))
        .collect();
    let letters = side_nav::tile_text(&names);
    placed
        .into_iter()
        .filter_map(|(area, p)| {
            let card = cards.iter().find(|c| c.id == p.id)?;
            Some(ProjectCardFacts {
                area: area.cloned(),
                icon: p.icon,
                colour: colours.get(&p.id).copied().unwrap_or(card.colour),
                letters: letters.get(&p.id).cloned().map(s).unwrap_or_default(),
                ..card.clone()
            })
        })
        .collect()
}

/// Every project as its card shows it, in the order SideNav lists `areas` and `loose`, from the
/// summary alone: issues at work, open milestones, decisions that wait on a person, done count.
pub fn all_projects(
    view: &View,
    areas: &[SideNavArea],
    loose: &[SideNavProject],
) -> Vec<ProjectCardFacts> {
    let waiting = waiting(view);
    let mut live: HashMap<&str, Vec<StateWord>> = HashMap::new();
    for a in running(view) {
        if let Some(issue) = a.issue.as_deref() {
            live.entry(issue).or_default().push(a.state);
        }
    }
    let square = |p: &temet_work_view::view::Project, i: &Issue| {
        let agents = live.get(i.id.as_str()).map_or(&[][..], Vec::as_slice);
        if agents.is_empty() && i.stopped.is_none() {
            return None;
        }
        let has = |state| agents.contains(&state);
        let needs = agents.is_empty()
            || has(StateWord::Blocked)
            || has(StateWord::Errored)
            || waiting.iter().any(|d| d.issue == i.id);
        let stage = p
            .stages
            .iter()
            .find(|st| i.column.as_deref() == Some(&st.name));
        Some(ProjectCardIssue {
            key: s(i.id.clone()),
            title: s(i.title.clone()),
            stage: stage.map_or_else(|| s(i.loop_word().name()), |st| s(st.name.clone())),
            colour: stage.and_then(|st| st.color.as_deref().and_then(Rgba::parse_hex)),
            look: if needs {
                SquareLook::Needs { sent_back: false }
            } else {
                SquareLook::AtWork {
                    idle: !has(StateWord::Working),
                }
            },
        })
    };
    let cards: Vec<ProjectCardFacts> = view
        .projects
        .iter()
        .map(|p| {
            let own = |i: &&Issue| project_of(&i.id) == p.id.0;
            let mut milestones: Vec<ProjectCardMilestone> = view
                .milestones
                .iter()
                .filter(|m| m.project == p.id && m.done < m.total)
                .map(|m| ProjectCardMilestone {
                    name: s(m.id.0.clone()),
                    figures: Some((m.done, m.total)),
                    issues: Vec::new(),
                })
                .collect();
            let mut loose = Vec::new();
            for i in view.issues.iter().filter(own) {
                let Some(square) = square(p, i) else { continue };
                let line = i
                    .milestone
                    .as_ref()
                    .and_then(|m| milestones.iter_mut().find(|l| l.name.as_ref() == m.0));
                match line {
                    Some(line) => line.issues.push(square),
                    None => loose.push(square),
                }
            }
            if !loose.is_empty() {
                milestones.push(ProjectCardMilestone {
                    name: s("No milestone"),
                    figures: None,
                    issues: loose,
                });
            }
            ProjectCardFacts {
                id: s(p.id.0.clone()),
                name: s(p.id.0.clone()),
                area: None,
                icon: None,
                colour: ProjectColour::nth(0),
                letters: SharedString::default(),
                at_work: view
                    .issues
                    .iter()
                    .filter(own)
                    .filter_map(|i| live.get(i.id.as_str()))
                    .filter(|states| states.iter().any(|s| *s != StateWord::Unknown))
                    .count(),
                waiting: waiting
                    .iter()
                    .filter(|d| project_of(&d.issue) == p.id.0)
                    .count(),
                done: p.done,
                milestones,
                work: ProjectWorkFacts {
                    project: s(p.id.0.clone()),
                    paused: p.paused_since.map(day_clock),
                    pending: false,
                },
            }
        })
        .collect();
    place_cards(&cards, areas, loose)
}

/// The figures over every project: what the cards count, and the agents that run, as the status
/// row counts them, with how many machines they run on.
pub fn world_facts(view: &View, cards: &[ProjectCardFacts]) -> WorldFacts {
    let agents: Vec<&Agent> = running(view).filter(|a| !a.stopped_by_person).collect();
    let machines: std::collections::HashSet<&str> =
        agents.iter().map(|a| a.machine.0.as_str()).collect();
    WorldFacts {
        at_work: cards.iter().map(|c| c.at_work).sum(),
        waiting: cards.iter().map(|c| c.waiting).sum(),
        agents: agents.len(),
        machines: machines.len(),
    }
}

/// The groups that work on `project`.
fn groups_of<'a>(view: &'a View, project: &ProjectId) -> Vec<&'a Group> {
    view.groups
        .iter()
        .filter(|g| g.projects.contains(project))
        .collect()
}

/// Whether a group works on a milestone: it names it, or names none, which takes every one.
fn takes(group: &Group, milestone: &str) -> bool {
    group.milestones.is_empty() || group.milestones.iter().any(|m| m.0 == milestone)
}

/// The agents that have not ended, in the view's order.
fn running(view: &View) -> impl Iterator<Item = &Agent> {
    view.agents.iter().filter(|a| a.state != StateWord::Ended)
}

/// The agents that have not ended and are on `issue`.
fn running_on<'a>(view: &'a View, issue: &'a str) -> impl Iterator<Item = &'a Agent> {
    running(view).filter(move |a| a.issue.as_deref() == Some(issue))
}

/// The live agents on `issue` as its card names them, so the board shows which issues are
/// being worked on.
pub fn card_agents(view: &View, issue: &str) -> Vec<IssueCardAgent> {
    let flow_stage = view
        .issues
        .iter()
        .find(|i| i.id == issue)
        .and_then(|i| i.column.as_deref())
        .and_then(|column| {
            project_stages(view, issue)
                .iter()
                .find(|s| s.name == column)
        })
        .map(|stage| {
            (
                s(stage.name.clone()),
                stage.color.as_deref().and_then(Rgba::parse_hex),
            )
        });
    running_on(view, issue)
        .map(|a| IssueCardAgent {
            id: s(a.id.0.clone()),
            label: s(a.id.0.clone()),
            status: agent_status(a.state).unwrap_or(Status::Idle),
            since_at: a.state_since_ms.map(clock),
            stage: agent_stage(view, a),
            flow_stage: flow_stage.clone(),
            stopped: a.stopped_by_person,
        })
        .collect()
}

/// The stage of the issue an agent is on, which its mark takes the colour of while it works.
fn agent_stage(view: &View, a: &Agent) -> Option<Stage> {
    let id = a.issue.as_deref()?;
    view.issues
        .iter()
        .find(|i| i.id == id)
        .map(|i| stage(i.loop_word()))
}

/// An agent as SideNav lists it: its id, the issue it is on, its state (idle when it is on no
/// issue) and how long it has been in it at `now_ms`, whether a person stopped it, and on hover
/// what it is doing and where it runs.
fn nav_agent(view: &View, a: &Agent, now_ms: u64) -> SideNavAgent {
    let status = listed_status(a);
    let runs = [Some(a.machine.0.as_str()), a.model.as_deref()]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    let detail = [a.state_text.as_str(), runs.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" \u{b7} ");
    SideNavAgent {
        id: s(a.id.0.clone()),
        name: s(a.id.0.clone()),
        on: a.issue.clone().map(SharedString::from),
        detail: (!detail.is_empty()).then(|| s(detail)),
        status,
        since: a.state_since_ms.map(|since| in_state(now_ms, since)),
        since_at: a.state_since_ms.map(clock),
        stage: agent_stage(view, a),
        stopping: false,
        stop_error: None,
        stopped: a.stopped_by_person,
    }
}

/// The groups that work on `project`, each with its agents under it: those that have not ended
/// and are on one of the project's issues or on none, and the agent a person stopped on one of its
/// issues, which stays, saying so, until a person starts the issue again.
pub fn nav_groups(view: &View, project: &ProjectId, now_ms: u64) -> Vec<SideNavGroup> {
    let stopped: Vec<&str> = view
        .issues
        .iter()
        .filter(|i| project_of(&i.id) == project.0)
        .filter_map(|i| i.stopped.as_ref().map(|a| a.0.as_str()))
        .collect();
    groups_of(view, project)
        .into_iter()
        .map(|g| SideNavGroup {
            id: s(g.id.0.clone()),
            name: s(g.name.clone()),
            note: milestones_note(g),
            agents: view
                .agents
                .iter()
                .filter(|a| a.group == g.id)
                .filter(|a| {
                    let here = a
                        .issue
                        .as_deref()
                        .is_none_or(|issue| project_of(issue) == project.0);
                    (a.state != StateWord::Ended && here) || stopped.contains(&a.id.0.as_str())
                })
                .map(|a| nav_agent(view, a, now_ms))
                .collect(),
        })
        .collect()
}

/// How many of the project's issues are at each stage, every stage in the daemon's order; done
/// is the view's count of done issues, which it does not list.
fn stage_counts(view: &View, issues: &[&Issue]) -> Vec<(Stage, usize)> {
    Stage::ALL
        .into_iter()
        .map(|st| {
            let n = if st == Stage::Done {
                view.done
            } else {
                issues.iter().filter(|i| stage(i.loop_word()) == st).count()
            };
            (st, n)
        })
        .collect()
}

fn summary(view: &View, issue: &Issue, now_ms: u64, counts: &Counts) -> IssueSummary {
    let status = issue_status(view, issue);
    IssueSummary {
        key: s(issue.id.clone()),
        title: s(issue.title.clone()),
        stage: stage(issue.loop_word()),
        squares: issue_squares(view, issue, status),
        failed: failure_of(view, issue).map(|f| s(f.sentence())),
        group: issue.group.as_ref().map(|group| {
            view.groups
                .iter()
                .find(|g| &g.id == group)
                .map_or_else(|| s(group.0.clone()), |g| s(g.name.clone()))
        }),
        milestone: issue.milestone.as_ref().map(|m| s(m.0.clone())),
        agents: card_agents(view, &issue.id),
        updated: issue.updated_ms.map_or_else(|| s(""), |t| ago(now_ms, t)),
        decisions: counts.get(&issue.id).map_or(0, |c| c.0),
        status,
    }
}

fn project_stages<'a>(view: &'a View, issue: &str) -> &'a [ProjectStage] {
    view.projects
        .iter()
        .find(|p| p.id.0 == project_of(issue))
        .map_or(&[], |p| &p.stages)
}

pub(crate) fn flow_look(look: StageLook, state: StageRowState, index: usize) -> SquareLook {
    let number = index as u32 + 1;
    match look {
        StageLook::Done => SquareLook::Done,
        StageLook::Next => SquareLook::Next(number),
        StageLook::Working => SquareLook::AtWork {
            idle: state == StageRowState::Idle,
        },
        StageLook::NeedsPerson => SquareLook::Needs { sent_back: false },
        StageLook::Waiting | StageLook::Unknown => SquareLook::Waiting(number),
    }
}

/// How the command of the stage `issue` is in failed, while the daemon lists it as a problem.
pub(crate) fn failure_of(view: &View, issue: &Issue) -> Option<StageFailure> {
    problem_key::stage_failure(&view.problems, &issue.id, issue.column.as_deref()?)
}

/// A square per stage of `issue`: its own stages once they are read, else the project's, from the
/// stage it is in. None while it is in a stage the project's flow does not have.
fn issue_squares(view: &View, issue: &Issue, status: IssueStatus) -> Vec<LineSquare> {
    let stages = project_stages(view, &issue.id);
    if issue.stages.is_empty() && stages.is_empty() {
        return loop_squares(stage(issue.loop_word()), status);
    }
    let failed = failure_of(view, issue).map(|f| f.stage);
    let square = |name: &str, look, color: Option<&str>| LineSquare {
        name: s(name),
        look: match failed.as_deref() == Some(name) {
            true => SquareLook::Needs { sent_back: false },
            false => look,
        },
        color: color.and_then(Rgba::parse_hex),
    };
    if !issue.stages.is_empty() {
        let rows = issue.stages.iter().enumerate();
        return rows
            .map(|(n, row)| {
                let look = flow_look(row.look, row.state, n);
                square(&row.stage, look, row.color.as_deref())
            })
            .collect();
    }
    let at = stages
        .iter()
        .position(|stage| issue.column.as_deref() == Some(&stage.name));
    if at.is_none() && issue.column.is_some() && status != IssueStatus::Done {
        return Vec::new();
    }
    let idle = !running_on(view, &issue.id).any(|a| a.state == StateWord::Working)
        && running_on(view, &issue.id).any(|a| a.state == StateWord::Idle);
    let person = match issue.status {
        StatusWord::Blocked => {
            status == IssueStatus::NeedsYou
                || issue.waits.iter().any(|w| w.kind == WaitKind::MainRed)
        }
        StatusWord::Unknown => status == IssueStatus::NeedsYou,
        _ => false,
    };
    let busy = issue.status == StatusWord::Busy || status == IssueStatus::Busy;
    stages
        .iter()
        .enumerate()
        .map(|(n, stage)| {
            let number = n as u32 + 1;
            let look = if status == IssueStatus::Done || at.is_some_and(|at| n < at) {
                SquareLook::Done
            } else if at != Some(n) {
                SquareLook::Waiting(number)
            } else if person {
                SquareLook::Needs { sent_back: false }
            } else if busy {
                SquareLook::AtWork { idle }
            } else {
                SquareLook::Next(number)
            };
            square(&stage.name, look, stage.color.as_deref())
        })
        .collect()
}

/// Whether `issue` is on the list of what needs a person: its project's, or a decision that waits.
fn needs_you(view: &View, issue: &Issue) -> bool {
    let listed = |p: &temet_work_view::view::Project| {
        p.attention.iter().any(|a| {
            a.issue == issue.id && !matches!(a.kind, AttentionKind::Next | AttentionKind::Unknown)
        })
    };
    let mut own = view.projects.iter();
    own.any(|p| p.id.0 == project_of(&issue.id) && listed(p))
        || waiting(view).iter().any(|d| d.issue == issue.id)
}

/// The status the milestone list files `issue` under.
pub fn issue_status(view: &View, issue: &Issue) -> IssueStatus {
    match issue.status {
        StatusWord::Done => return IssueStatus::Done,
        _ if needs_you(view, issue) => return IssueStatus::NeedsYou,
        StatusWord::New => return IssueStatus::NotStarted,
        StatusWord::Busy => return IssueStatus::Busy,
        StatusWord::Waiting => return IssueStatus::Between,
        StatusWord::Blocked if issue.depends_on.is_empty() => return IssueStatus::Between,
        StatusWord::Blocked => return IssueStatus::Waits,
        StatusWord::Unknown => {}
    }
    let blocked = running_on(view, &issue.id)
        .any(|a| matches!(a.state, StateWord::Blocked | StateWord::Errored));
    status_of(StatusFacts {
        needs_you: blocked,
        agent: running_on(view, &issue.id).next().is_some(),
        waits: !issue.waits.is_empty()
            || issue
                .depends_on
                .iter()
                .any(|d| view.issues.iter().any(|i| &i.id == d)),
        not_started: matches!(
            issue.loop_word(),
            StageWord::New | StageWord::Ready | StageWord::Unknown
        ),
    })
}

/// The line the milestone's work list gives `issue`, when an agent works on it: its most urgent
/// agent, how many there are, and how long the agent has been in its state at `now_ms`.
pub fn work_line(view: &View, issue: &Issue, now_ms: u64) -> Option<WorkFacts> {
    let rank = |a: &Agent| match a.state {
        StateWord::Blocked | StateWord::Errored => 0u8,
        StateWord::Working => 1,
        _ => 2,
    };
    let agents: Vec<&Agent> = running_on(view, &issue.id).collect();
    let lead = agents.iter().min_by_key(|a| rank(a))?;
    Some(WorkFacts {
        key: s(issue.id.clone()),
        number: s(number(&issue.id)),
        title: s(issue.title.clone()),
        stage: stage(issue.loop_word()),
        round: usize::from(issue.round),
        agent: s(lead.id.0.clone()),
        runtime: lead.runtime.clone().map(s),
        agents: agents.len(),
        worked: lead
            .state_since_ms
            .map_or_else(|| s(""), |since| in_state(now_ms, since)),
        state: agent_status(lead.state).unwrap_or(Status::Idle),
        since_at: lead.state_since_ms.map(clock),
        rank: rank(lead),
    })
}

/// The work lines of `issues`, the most urgent first.
fn work_lines(view: &View, issues: &[&Issue], now_ms: u64) -> Vec<WorkFacts> {
    let mut lines: Vec<WorkFacts> = issues
        .iter()
        .filter_map(|i| work_line(view, i, now_ms))
        .collect();
    lines.sort_by_key(|l| l.rank);
    lines
}

/// The facts the pane shows for an issue: Group, Waits for, Pull request with its checks, and
/// Tracker, each left out when the view has nothing for it.
pub fn facts(view: &View, issue: &Issue) -> Vec<IssueFact> {
    let fact = |label: &str, value: FactValue| IssueFact {
        label: s(label),
        value,
    };
    let group = issue.group.as_ref().map(|id| {
        view.groups
            .iter()
            .find(|g| &g.id == id)
            .map_or_else(|| s(id.0.clone()), |g| s(g.name.clone()))
    });
    let mut out = vec![fact(
        "Group",
        FactValue::Text(group.unwrap_or_else(|| s("None yet"))),
    )];
    if !issue.depends_on.is_empty() {
        out.push(fact(
            "Waits for",
            FactValue::Keys(issue.depends_on.iter().map(|k| s(k.clone())).collect()),
        ));
    }
    if let Some(number) = issue.pulls.first().and_then(|p| p.number.parse().ok()) {
        out.push(fact(
            "Pull request",
            FactValue::Pull {
                number,
                checks: issue.checks_ok,
            },
        ));
    }
    let project = view
        .projects
        .iter()
        .find(|p| p.id.0 == project_of(&issue.id));
    let key = number(&issue.id);
    let text = match project.and_then(|p| p.tracker_name.as_deref()) {
        Some(name) => s(format!("{name}#{key}")),
        None => s(issue.id.clone()),
    };
    let url = project
        .and_then(|p| p.issues_url.as_deref())
        .map(|base| s(format!("{}/{key}", base.trim_end_matches('/'))));
    out.push(fact("Tracker", FactValue::Link { text, url }));
    out
}

/// An agent as Assign lists it: its id, and the issue it is on now, or "free" when it is on none.
/// An agent the view does not list has its id alone.
fn actions_agent(view: &View, id: &str) -> IssueActionsAgent {
    let on = view
        .agents
        .iter()
        .find(|a| a.id.0 == id)
        .map(|a| match &a.issue {
            Some(issue) => s(issue.clone()),
            None => s("free"),
        });
    IssueActionsAgent {
        id: s(id),
        label: s(id),
        detail: on,
    }
}

/// The agents a person may assign to `issue` now, as the daemon's rule gives them.
pub fn assignable(view: &View, issue: &Issue) -> Vec<IssueActionsAgent> {
    issue
        .assignable
        .iter()
        .map(|id| actions_agent(view, &id.0))
        .collect()
}

/// The agents on `issue` now, which a person may unassign or stop: not ended, not taken off it or
/// stopped by a person, and not an investigator. Each says where it runs and on which model, as
/// "machine · model".
pub fn assigned(view: &View, issue: &Issue) -> Vec<IssueActionsAgent> {
    view.agents
        .iter()
        .filter(|a| a.issue.as_deref() == Some(issue.id.as_str()))
        .filter(|a| {
            a.state != StateWord::Ended
                && !a.unassigned
                && !a.stopped_by_person
                && a.role != "investigator"
        })
        .map(|a| IssueActionsAgent {
            id: s(a.id.0.clone()),
            label: s(a.id.0.clone()),
            detail: Some(s([Some(a.machine.0.as_str()), a.model.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" \u{b7} "))),
        })
        .collect()
}

/// An issue's pane: its facts, and what the view holds about its plan, pull request, decisions
/// and Stages card, and what its actions menu offers. A tab whose data is empty is `None`, so the
/// pane does not show it. Its decisions come costliest to undo first.
fn detail(view: &View, issue: &Issue, counts: &Counts) -> IssueDetail {
    let plan = (!issue.checks.is_empty()).then(|| IssuePlan {
        folder: None,
        merge: None,
        checks: issue
            .checks
            .iter()
            .map(|c| PlanCheck {
                done_when: s(c.done_when.clone()),
                proven_by: s(c.proven_by.clone()),
                status: check_status(c.state),
                status_text: None,
            })
            .collect(),
    });
    let many = issue.pulls.len() > 1;
    let pull = issue.pulls.first().and_then(|p| {
        Some(IssuePullRequest {
            number: p.number.parse().ok()?,
            repo: many.then(|| s(p.repo.0.clone())),
            merged: Some(p.merged),
            branch: None,
            ci: Some(match issue.checks_ok {
                Some(true) => Status::Passed,
                Some(false) => Status::Failed,
                None => Status::Running,
            }),
            ci_text: None,
            lines: None,
            files: None,
        })
    });
    let mut own: Vec<&Decision> = view
        .decisions
        .iter()
        .filter(|d| d.issue == issue.id)
        .collect();
    own.sort_by_key(|d| (rank(undo_cost(d.cost)), d.id));
    let open = counts.get(&issue.id).map_or(0, |c| c.1);
    let decisions: Vec<IssueDecision> = own.into_iter().map(issue_decision).collect();
    IssueDetail {
        version: issue.version,
        editor: issue.editor.clone(),
        updated_ms: issue.updated_ms,
        notes: issue.notes.clone(),
        messages: issue.messages.clone(),
        used: issue.used.clone(),
        labels_repo: view
            .projects
            .iter()
            .find(|p| issue.id.starts_with(&format!("{}#", p.id)))
            .filter(|p| {
                p.issues_url
                    .as_deref()
                    .is_some_and(|u| u.starts_with("https://github.com/"))
            })
            .and_then(|p| p.tracker_name.clone()),
        tracker_url: view
            .projects
            .iter()
            .find(|p| p.id.0 == project_of(&issue.id))
            .and_then(|p| p.issues_url.as_ref())
            .map(|base| format!("{}/{}", base.trim_end_matches('/'), number(&issue.id))),
        agents: view
            .agents
            .iter()
            .filter(|a| a.issue.as_deref() == Some(issue.id.as_str()))
            .cloned()
            .collect(),
        choices: issue.choices.clone(),
        offers: issue.offers.clone(),
        id: temet_work_view::ids::IssueId::parse(&issue.id),
        moves: issue.moves.iter().cloned().map(s).collect(),
        board_moves: issue
            .board_moves()
            .map(|(word, name)| (s(word.name()), s(name)))
            .collect(),
        assignable: assignable(view, issue),
        assigned: assigned(view, issue),
        stopped: issue.stopped.as_ref().map(|a| s(a.0.clone())),
        start: {
            let (stage, barred) = temet_work_view::attention::start(issue, view.held);
            let idle = issue.stopped.is_none()
                && matches!(issue.status, StatusWord::New | StatusWord::Waiting);
            stage
                .filter(|_| idle)
                .map(|stage| (s(stage), barred.map(s)))
        },
        round: usize::from(issue.round),
        facts: facts(view, issue),
        plan,
        pull,
        card: crate::stages::CardIssue::of(view, issue),
        decisions: (!decisions.is_empty()).then_some(decisions),
        open,
        person_checks: issue
            .person_checks
            .iter()
            .map(|c| RefineCheck {
                done_when: s(c.done_when.clone()),
                proven_by: s(c.proven_by.clone()),
            })
            .collect(),
    }
}

/// For a milestone no group of the project takes: "no group takes it", and how many of its
/// issues a group still holds, out of scope.
fn scope_note(groups: &[&Group], milestone: &str, issues: &[&Issue]) -> Option<SharedString> {
    if groups.iter().any(|g| takes(g, milestone)) {
        return None;
    }
    let held: Vec<&Issue> = issues
        .iter()
        .filter(|i| i.milestone.as_ref().is_some_and(|m| m.0 == milestone))
        .filter(|i| i.group.is_some())
        .copied()
        .collect();
    let mut holders: Vec<&str> = Vec::new();
    for i in &held {
        let id = i.group.as_ref().map_or("", |g| g.0.as_str());
        let name = groups
            .iter()
            .find(|g| g.id.0 == id)
            .map_or(id, |g| g.name.as_str());
        if !holders.contains(&name) {
            holders.push(name);
        }
    }
    Some(s(match held.len() {
        0 => "no group takes it".to_string(),
        n => format!(
            "no group takes it \u{b7} {n} held by {}, out of scope",
            holders.join(", ")
        ),
    }))
}

/// The milestones of `project` that have open issues, with them, in the view's order, then one
/// for the issues that name none. A milestone with nothing open is counted in its tracker, not
/// listed.
fn milestones(view: &View, project: &ProjectId, now_ms: u64, counts: &Counts) -> Vec<Milestone> {
    let issues: Vec<&Issue> = view
        .issues
        .iter()
        .filter(|i| project_of(&i.id) == project.0)
        .collect();
    let groups = groups_of(view, project);
    let listed: Vec<&ViewMilestone> = view
        .milestones
        .iter()
        .filter(|m| &m.project == project)
        .collect();
    let mut out: Vec<Milestone> = listed
        .iter()
        .map(|m| Milestone {
            name: s(m.id.0.clone()),
            due: m.due.as_deref().map(due),
            done: m.done,
            total: m.total,
            note: scope_note(&groups, &m.id.0, &issues),
            taken: groups.iter().any(|g| takes(g, &m.id.0)),
            run: m.run.clone(),
            issues: issues
                .iter()
                .filter(|i| i.milestone.as_ref() == Some(&m.id))
                .map(|i| summary(view, i, now_ms, counts))
                .collect(),
            work: work_lines(
                view,
                &issues
                    .iter()
                    .filter(|i| i.milestone.as_ref() == Some(&m.id))
                    .copied()
                    .collect::<Vec<_>>(),
                now_ms,
            ),
        })
        .filter(|m| !m.issues.is_empty())
        .collect();
    let loose: Vec<IssueSummary> = issues
        .iter()
        .filter(|i| {
            i.milestone
                .as_ref()
                .is_none_or(|name| !listed.iter().any(|m| &m.id == name))
        })
        .map(|i| summary(view, i, now_ms, counts))
        .collect();
    if !loose.is_empty() {
        out.push(Milestone {
            name: s("No milestone"),
            due: None,
            done: 0,
            total: loose.len(),
            note: None,
            taken: true,
            run: MilestoneRun::default(),
            work: work_lines(
                view,
                &issues
                    .iter()
                    .filter(|i| {
                        i.milestone
                            .as_ref()
                            .is_none_or(|name| !listed.iter().any(|m| &m.id == name))
                    })
                    .copied()
                    .collect::<Vec<_>>(),
                now_ms,
            ),
            issues: loose,
        });
    }
    out
}

/// Adds creations to the list until the tracker supplies the issue itself.
pub fn with_creations<'a>(
    mut cards: Vec<Milestone>,
    writes: impl Iterator<Item = &'a temet_work_view::view::WriteLine>,
) -> Vec<Milestone> {
    use temet_work_view::view::WriteState;
    for w in writes {
        let done = if let WriteState::Done { made } = &w.state {
            Some(*made)
        } else {
            None
        };
        let is_issue = w.kind == "issue";
        if matches!(w.state, WriteState::Unknown)
            || (!is_issue && (w.kind != "milestone" || done.is_none()))
        {
            continue;
        }
        let name = if is_issue {
            w.milestone
                .as_ref()
                .map_or("No milestone", |m| m.0.as_str())
        } else {
            &w.title
        };
        let key = done.map_or_else(
            || format!("write:{}", w.id),
            |n| format!("{}#{n}", w.project),
        );
        if is_issue
            && cards
                .iter()
                .any(|m| m.issues.iter().any(|i| i.key.as_ref() == key))
        {
            continue;
        }
        let idx = cards
            .iter()
            .position(|m| m.name.as_ref() == name)
            .unwrap_or_else(|| {
                cards.push(Milestone {
                    name: s(name.to_string()),
                    done: 0,
                    total: 0,
                    due: None,
                    note: None,
                    taken: false,
                    issues: vec![],
                    work: vec![],
                    run: MilestoneRun::default(),
                });
                cards.len() - 1
            });
        if is_issue {
            cards[idx].issues.push(IssueSummary {
                key: s(key),
                title: s(w.title.clone()),
                stage: Stage::New,
                squares: vec![],
                failed: None,
                group: None,
                milestone: w.milestone.as_ref().map(|m| s(m.0.clone())),
                agents: vec![],
                updated: s(""),
                decisions: 0,
                status: IssueStatus::NotStarted,
            });
        }
    }
    cards
}

/// The name of the board's column `issue` is in: its stage's.
fn column_of(issue: &Issue) -> &str {
    issue.column.as_deref().unwrap_or(&issue.stage)
}

/// The board's columns: `stages`, the project's flow, then each stage only an issue's own workflow
/// has, while an issue of `own` is in it.
fn board_columns(stages: &[ProjectStage], own: &[&Issue]) -> Vec<BoardColumn> {
    let mut columns: Vec<BoardColumn> = stages
        .iter()
        .map(|stage| BoardColumn {
            name: s(stage.name.clone()),
            icon: stage_icon(&stage.name, stage.kind),
            color: stage.color.as_deref().and_then(Rgba::parse_hex),
            in_flow: true,
        })
        .collect();
    for issue in own {
        let name = column_of(issue);
        if columns.iter().any(|c| c.name == name) {
            continue;
        }
        let row = issue.stages.iter().find(|row| row.stage == name);
        columns.push(BoardColumn {
            name: s(name),
            icon: stage_icon(name, StageKind::Unknown),
            color: row
                .and_then(|row| row.color.as_deref())
                .and_then(Rgba::parse_hex),
            in_flow: false,
        });
    }
    columns
}

/// The board's lanes: one per milestone the List shows, in the same order, closed at first when
/// no group of the project takes it; each card with its open decisions.
fn lanes(
    view: &View,
    milestones: &[Milestone],
    details: &HashMap<SharedString, IssueDetail>,
    counts: &Counts,
    columns: Option<&[BoardColumn]>,
) -> Vec<BoardLane> {
    let issues: HashMap<_, _> = view
        .issues
        .iter()
        .map(|issue| (issue.id.as_str(), issue))
        .collect();
    milestones
        .iter()
        .map(|m| BoardLane {
            id: m.name.clone(),
            title: m.name.clone(),
            note: m.note.clone(),
            default_open: m.taken,
            issues: m
                .issues
                .iter()
                .filter_map(|i| {
                    let issue = issues.get(i.key.as_ref())?;
                    let (column, moves) = if columns.is_some() {
                        (
                            s(column_of(issue)),
                            issue
                                .moves
                                .iter()
                                .map(|target| s(target.strip_prefix("flow:").unwrap_or(target)))
                                .collect(),
                        )
                    } else {
                        (
                            s(i.stage.name()),
                            issue.loop_moves().map(|word| s(word.name())).collect(),
                        )
                    };
                    Some(BoardIssue {
                        key: i.key.clone(),
                        title: i.title.clone(),
                        stage: i.stage,
                        column,
                        agents: card_agents(view, &i.key),
                        decisions: counts.get(i.key.as_ref()).map_or(0, |c| c.1),
                        updated: (!i.updated.is_empty()).then(|| i.updated.clone()),
                        moves: Some(moves),
                        assignable: Some(
                            details
                                .get(&i.key)
                                .map(|d| d.assignable.iter().map(|a| a.id.clone()).collect())
                                .unwrap_or_default(),
                        ),
                    })
                })
                .collect(),
        })
        .collect()
}

/// The Project page's view of `view`, for `project` or, when none is named or it is not in the
/// view, the first project. `now_ms` is the clock, in milliseconds since 1970, for "4 min ago".
/// `None` when the view lists no projects.
pub fn project_view(view: &View, project: Option<&ProjectId>, now_ms: u64) -> Option<ProjectView> {
    project_view_with(view, project, now_ms, &counts_of(view))
}

/// [`project_view`] with the decision counts of each issue given, for a view that lists the
/// decisions of the issues followed only.
pub fn project_view_with(
    view: &View,
    project: Option<&ProjectId>,
    now_ms: u64,
    counts: &Counts,
) -> Option<ProjectView> {
    let shown = project
        .and_then(|id| view.projects.iter().find(|p| &p.id == id))
        .or_else(|| view.projects.first())?;
    let id = &shown.id;

    let mut facts = Vec::new();
    let issues_url = shown
        .issues_url
        .as_ref()
        .or_else(|| shown.area.as_ref().and_then(|a| a.issues_url.as_ref()));
    if let Some(url) = issues_url {
        facts.push(PageFact {
            label: s("Issues"),
            value: tracker_fact(url, shown.tracker_name.as_deref()),
            icon: Some(IconName::Link),
        });
    }
    if let Some(url) = &shown.code_url {
        facts.push(PageFact {
            label: s("Code"),
            value: address(url),
            icon: Some(IconName::GitBranch),
        });
    }
    facts.push(PageFact {
        label: s("Done"),
        value: s(match shown.done {
            1 => "1 issue".to_string(),
            n => format!("{n} issues"),
        }),
        icon: Some(IconName::Tick),
    });

    let own: Vec<&Issue> = view
        .issues
        .iter()
        .filter(|i| project_of(&i.id) == id.0)
        .collect();
    let columns = (own.is_empty()
        || !shown.stages.is_empty()
        || own.iter().any(|i| i.status != StatusWord::Unknown))
    .then(|| board_columns(&shown.stages, &own));
    let details = own
        .iter()
        .map(|i| (s(i.id.clone()), detail(view, i, counts)))
        .collect();
    let milestones = milestones(view, id, now_ms, counts);
    let (areas, projects) = projects(view, id, now_ms);
    let cards = all_projects(view, &areas, &projects);
    let all = AllView {
        line: world_facts(view, &cards),
        cards,
        machines: all_agents(view, now_ms),
        agents: view.agents.clone(),
        decisions: waiting(view)
            .into_iter()
            .map(|d| {
                let mut row = issue_decision(d);
                row.decision.issue = Some(s(d.issue.clone()));
                row
            })
            .collect(),
        attention: view
            .projects
            .iter()
            .flat_map(|p| p.attention.iter().map(|a| (s(p.id.0.clone()), a.clone())))
            .collect(),
    };
    Some(ProjectView {
        all,
        areas,
        projects,
        project: s(id.0.clone()),
        tracker_id: shown.tracker_id.clone(),
        tracker_name: shown.tracker_name.clone(),
        open_milestones: view
            .milestones
            .iter()
            .filter(|m| &m.project == id && m.listed)
            .map(|m| m.id.0.clone())
            .collect(),
        writes: view
            .writes
            .iter()
            .filter(|w| &w.project == id)
            .cloned()
            .collect(),
        stages: stage_counts(view, &own),
        title: s(id.0.clone()),
        facts,
        issues_url: issues_url.cloned().map(s),
        problems: problems(view),
        lanes: lanes(view, &milestones, &details, counts, columns.as_deref()),
        columns,
        groups: agent_groups(view, id, now_ms),
        milestones,
        details,
        daemon: DaemonView {
            status: status(
                view,
                shown
                    .tracker
                    .clone()
                    .map(|t| (shown.id.clone(), t, shown.channel)),
            ),
            ..daemon(view, now_ms)
        },
        machine: (*view.machine).clone(),
    })
}

/// "38 min" for a hold of that long, "under a minute" for less, "2 h 5 min" past an hour.
pub fn held_for(now_ms: u64, since_ms: u64) -> SharedString {
    let minutes = now_ms.saturating_sub(since_ms) / 60_000;
    s(match minutes {
        0 => "under a minute".to_string(),
        1..=59 => format!("{minutes} min"),
        _ if minutes.is_multiple_of(60) => format!("{} h", minutes / 60),
        _ => format!("{} h {} min", minutes / 60, minutes % 60),
    })
}

/// A time as the clock on the wall shows it, such as 14:52, in the zone the app runs in (UTC under
/// cargo, as `.cargo/config.toml` sets it).
/// The day and the time of day of `at_ms`, such as "20 Dec 18:58".
pub fn day_clock(at_ms: u64) -> SharedString {
    let time = i64::try_from(at_ms)
        .ok()
        .and_then(chrono::DateTime::from_timestamp_millis);
    time.map_or_else(SharedString::default, |time| {
        let time = time.with_timezone(&chrono::Local);
        time.format("%-d %b %H:%M").to_string().into()
    })
}

pub fn clock(at_ms: u64) -> SharedString {
    use chrono::{Local, TimeZone};
    let at = i64::try_from(at_ms).unwrap_or(i64::MAX);
    s(Local
        .timestamp_millis_opt(at)
        .single()
        .map_or_else(String::new, |t| t.format("%H:%M").to_string()))
}

/// The accounts, machines and last read that the StatusBar shows, beside the `tracker` of the
/// project on show.
fn status(view: &View, tracker: Option<Tracker>) -> StatusData {
    StatusData {
        accounts: view.accounts.clone(),
        machines: view.machines.clone(),
        tracker,
        watch: crate::daemon::Watch {
            last_read_ms: view.as_of_ms,
            ..Default::default()
        },
    }
}

/// What the StatusBar says of the daemon: it answers, whether a person holds it, since when and
/// for how long, and how many agents run and work.
fn daemon(view: &View, now_ms: u64) -> DaemonView {
    let agents: Vec<&Agent> = running(view).filter(|a| !a.stopped_by_person).collect();
    DaemonView {
        status: Default::default(),
        answering: true,
        held: view.held,
        held_since: view.held.then_some(view.held_since).flatten().map(clock),
        held_for: view
            .held
            .then_some(view.held_since)
            .flatten()
            .map(|since| held_for(now_ms, since)),
        agents: agents.len(),
        working: agents
            .iter()
            .filter(|a| a.issue.is_some() && a.state == StateWord::Working)
            .count(),
    }
}

/// The notice about the connection. A view with no projects has nothing to keep on show, so a
/// problem with it is told at once.
pub fn notice(
    view: Option<&View>,
    problem: Option<&DaemonProblem>,
    path: &Path,
    recovery: &Recovery,
) -> Option<Notice> {
    let board = view.is_some_and(|v| problem.is_none() || !v.projects.is_empty());
    diagnosis::notice(board, problem, path, recovery)
}

/// Puts the daemon's last answer on the page: the mapped view of the project the person chose,
/// kept through a failed ask as a stale one, and the notice. The person's choices stay
/// (`Project::set_view`), and the first view opens its first issue.
pub fn show(
    page: &mut Project,
    view: Option<&View>,
    problem: Option<&DaemonProblem>,
    path: &Path,
    now_ms: u64,
) {
    let recovery = Recovery::default();
    show_with(
        page,
        view,
        view.map(counts_of),
        problem,
        path,
        now_ms,
        &recovery,
    );
}

/// [`show`] with the decision counts of each issue given, as the daemon's items hold them, and
/// what the person can do about the connection.
pub fn show_with(
    page: &mut Project,
    view: Option<&View>,
    counts: Option<Counts>,
    problem: Option<&DaemonProblem>,
    path: &Path,
    now_ms: u64,
    recovery: &Recovery,
) {
    let answering = problem.is_none();
    let at_rest = match problem {
        Some(DaemonProblem::NoSocket { .. }) => view.map(stopped),
        _ => None,
    };
    let view = at_rest.as_ref().or(view);
    let counts = std::rc::Rc::new(counts.unwrap_or_default());
    let map = {
        let counts = counts.clone();
        move |view: &View, chosen: Option<&SharedString>| {
            let chosen = chosen.map(|id| ProjectId::new(id.to_string()));
            project_view_with(view, chosen.as_ref(), now_ms, &counts).map(|mut mapped| {
                mapped.daemon.answering = answering;
                if !answering {
                    mapped.daemon.status.watch.failed_ms = Some(now_ms);
                }
                mapped
            })
        }
    };
    page.set_view(view.and_then(|v| map(v, page.chosen())));
    if let Some(view) = view.filter(|v| v.projects.is_empty()) {
        page.hear_problems(problems(view));
        let mut line = daemon(view, now_ms);
        line.answering = answering;
        line.status = status(view, None);
        if !answering {
            line.status.watch.failed_ms = Some(now_ms);
        }
        page.set_no_projects(line, answering.then(|| diagnosis::no_projects(path)));
    }
    page.set_source(view.cloned().map(|view| {
        let source: crate::pages::project::Source =
            std::rc::Rc::new(move |chosen: Option<&SharedString>| map(&view, chosen));
        source
    }));
    page.set_no_board(match problem {
        Some(problem) => problem.answered().then(|| s("No current board")),
        None => view.is_none().then(|| s("Connecting")),
    });
    let notice = notice(view, problem, path, recovery);
    page.set_newer_build(diagnosis::newer_build(notice.as_ref(), recovery));
    page.set_notice(notice);
}

/// [`show_with`] for the daemon entity's current state, at the clock's time. Returns whether
/// another run answers than the one the page showed.
pub fn sync(page: &mut Project, daemon: &Daemon) -> bool {
    page.set_watch(daemon.watch.clone());
    let another = page.set_run(daemon.run());
    page.set_only_shown(daemon.only_shown());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let counts = daemon
        .view()
        .map(|_| daemon.mirror().decision_counts().into_iter().collect());
    page.set_open_issues(open_issues(daemon.mirror()));
    show_with(
        page,
        daemon.view(),
        counts,
        daemon.problem(),
        daemon.path(),
        now,
        &daemon.recovery(),
    );
    another
}
