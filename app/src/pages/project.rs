//! Project: one project. The left column is SideNav: the projects in
//! their areas, and under each project its groups and their agents; a click on a project shows
//! it, and a click on an agent opens its issue. The column keeps the width the person dragged it
//! to and folds to the rail, for the life of the window. The middle has the page head with View
//! and Group by, the daemon's problems, and the issues as a board of stages or a list of
//! milestones, each issue saying how many of its decisions are open, or the project's agents as
//! one dense row each under their groups (Agents); the right has the issue open
//! in the pane. On the board the pane lies over the board's right, so its columns keep their
//! width. The status row says whether the daemon answers and is held, with Hold or Resume, and how
//! many agents run.
//!
//! The pane's actions menu sends the daemon a person's request: Move to sends `temet-work move`,
//! Assign and Unassign send `temet-work assign` and `unassign`, Start again sends `temet-work
//! start`, and each answer shows in a toast, a refusal in a danger toast. Stop sends `temet-work
//! stop`, and the agent's row in SideNav says what became of it. Refine opens RefineDialog, whose
//! Save sends `temet-work refine` and shows a refusal in the dialog. An overturn waits for #238's
//! command, so the page passes DecisionRow no handler.
//!
//! The Projects bar's Add project opens AddProjectDialog: Read sends `read_repo`, the questions'
//! Next sends `add_project` with `print`, and Add sends `add_project`, each answer or refusal
//! shown in the dialog.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    App, Context, FocusHandle, IntoElement, ParentElement, Pixels, Render, SharedString, Task,
    WeakEntity, Window,
};
use temet_work_core::Command;
use temet_work_core::ids::{AgentId, IssueId};
use temet_work_core::model::Check;
use temet_work_core::view::StageWord;

use crate::components::Intent;
use crate::components::controls::segmented_control::{SegmentedControl, SegmentedControlOption};
use crate::components::feedback::callout::Callout;
use crate::components::feedback::{OverlayToaster, Toast};
use crate::components::labels::icon::IconName;
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::status_tag::{Status, StatusTag};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::property_list::{PropertyItem, PropertyLink};
use crate::components::motion::{self, Change};
use crate::components::surfaces::app_shell::AppShell;
use crate::components::surfaces::status_bar::StatusBar;
use crate::composites::board::stage_board::{BoardLane, StageBoard};
use crate::composites::daemon::hold_control::{HoldCommand, HoldControl};
use crate::composites::daemon::problem_list::{Problem, ProblemList};
use crate::composites::issues::issue_actions::{IssueActions, IssueActionsAgent};
use crate::composites::issues::issue_card::Dismiss;
use crate::composites::issues::issue_pane::{
    IssueDecision, IssuePane, IssuePlan, IssuePullRequest, IssueTab,
};
use crate::composites::issues::issue_table::{GroupBy, IssueSummary, IssueTable, key_column};
use crate::composites::issues::refine_dialog::{RefineCheck, RefineDialog, Sending};
use crate::composites::issues::review_rounds::ReviewRound;
use crate::composites::milestones::milestone_panel::MilestonePanel;
use crate::composites::navigation::group_list::{GroupList, GroupListGroup};
use crate::composites::navigation::page_header::{PageFact, PageHeader};
use crate::composites::navigation::side_nav::{
    SideNav, SideNavAgent, SideNavArea, SideNavPlace, SideNavProject, move_area, move_project,
};
use crate::composites::projects::add_project_dialog::{
    self, AddDraft, AddEvent, AddProjectDialog, AddScreen, AddSending,
};

/// What the Project page shows, in the shape of its parts' props.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectView {
    /// The areas and their projects.
    pub areas: Vec<SideNavArea>,
    /// The projects in no area, at the top level.
    pub projects: Vec<SideNavProject>,
    /// The id of the project on screen.
    pub project: SharedString,
    /// How many of the project's issues are at each stage, every stage in the daemon's order.
    /// The page draws no StageCounts now; the board's lanes say their own.
    pub stages: Vec<(Stage, usize)>,
    /// The page title: the project's name.
    pub title: SharedString,
    /// Where the project's issues and code live.
    pub facts: Vec<PageFact>,
    /// What the daemon reports wrong now.
    pub problems: Vec<Problem>,
    /// The milestones with open issues, for the list.
    pub milestones: Vec<Milestone>,
    /// The same issues as the board's lanes.
    pub lanes: Vec<BoardLane>,
    /// The groups that work on the project and their live agents, for the Agents view.
    pub groups: Vec<GroupListGroup>,
    /// The ids of every group the daemon's view lists, of every project: Add project's group
    /// answer among them joins that group, and any other makes a new one.
    pub group_ids: Vec<SharedString>,
    /// What each issue's pane shows beyond its row, by key.
    pub details: HashMap<SharedString, IssueDetail>,
    /// What the status row says of the daemon.
    pub daemon: DaemonView,
}

/// What the status row says of the daemon: whether it answers, whether a person holds it, since
/// when and for how long, and how many agents run and how many of them work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DaemonView {
    /// False while no daemon answers on its socket, or the view is stale.
    pub answering: bool,
    pub held: bool,
    /// When the hold began, such as 14:52.
    pub held_since: Option<SharedString>,
    /// How long it has held, such as "38 min".
    pub held_for: Option<SharedString>,
    /// The agents that run: not ended, and not stopped by a person.
    pub agents: usize,
    /// Those of them at work on an issue.
    pub working: usize,
}

impl DaemonView {
    /// "7 agents · 5 working", "1 agent · none working".
    pub fn agents_line(&self) -> String {
        let agents = match self.agents {
            1 => "1 agent".to_string(),
            n => format!("{n} agents"),
        };
        let working = match self.working {
            0 => "none".to_string(),
            n => n.to_string(),
        };
        format!("{agents} \u{b7} {working} working")
    }
}

/// Something to tell the person about where the page's data comes from, such as the daemon not
/// answering: a Callout above the page's content, or alone when the page has no view.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub intent: Intent,
    pub title: SharedString,
    /// The lines under the title.
    pub lines: Vec<SharedString>,
}

/// A milestone and its open issues.
#[derive(Clone, Debug, PartialEq)]
pub struct Milestone {
    pub name: SharedString,
    pub due: Option<SharedString>,
    /// How many of its issues are done; they are not listed.
    pub done: usize,
    /// How many issues it has, done or not.
    pub total: usize,
    /// Muted text after its figures, such as "no group takes it".
    pub note: Option<SharedString>,
    /// Whether a group of the project takes it; its board lane starts closed when none does.
    pub taken: bool,
    pub issues: Vec<IssueSummary>,
}

/// A fact's value in the issue's pane.
#[derive(Clone, Debug, PartialEq)]
pub enum FactValue {
    Text(SharedString),
    /// Issue keys, each a link that opens that issue in the pane.
    Keys(Vec<SharedString>),
    /// A pull request's number and whether its checks passed; none until they finish.
    Pull {
        number: u32,
        checks: Option<bool>,
    },
    /// Text that links to a web address, such as the issue in its tracker.
    Link {
        text: SharedString,
        url: Option<SharedString>,
    },
}

/// One row of the facts panel in the issue's pane.
#[derive(Clone, Debug, PartialEq)]
pub struct IssueFact {
    pub label: SharedString,
    pub value: FactValue,
}

/// What an issue's pane shows beyond its row: its review round, its facts and the tabs it has
/// data for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IssueDetail {
    /// The issue as the daemon's commands name it; none when there is no daemon to send to.
    pub id: Option<IssueId>,
    /// The stages a person may move it to, as the daemon lists them; Move to offers these.
    pub moves: Vec<Stage>,
    /// The agents a person may assign to it now, each with the issue it is on now.
    pub assignable: Vec<IssueActionsAgent>,
    /// The agents on it now, which a person may unassign or stop.
    pub assigned: Vec<IssueActionsAgent>,
    /// The agent a person stopped on it, while nothing starts on it until a person starts it
    /// again: Start again is in its menu.
    pub stopped: Option<SharedString>,
    /// The review round it is in; 0 before its first review.
    pub round: usize,
    pub facts: Vec<IssueFact>,
    pub plan: Option<IssuePlan>,
    pub pull: Option<IssuePullRequest>,
    pub rounds: Option<Vec<ReviewRound>>,
    pub decisions: Option<Vec<IssueDecision>>,
    /// How many of its decisions a person can still overturn (`view_map::is_open`), as its card
    /// says.
    pub open: usize,
    /// The checks a person holds it to, apart from the plan's; RefineDialog opens with these when
    /// there are any.
    pub person_checks: Vec<RefineCheck>,
}

impl IssueDetail {
    /// How many of its decisions are open: not overturned and before their point, as the card's
    /// foot counts them.
    pub fn open_decisions(&self) -> usize {
        self.open
    }
}

/// What the middle column shows: the issues as a board of stages or a list of milestones, or
/// the project's agents under their groups.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ViewMode {
    Board,
    #[default]
    List,
    Agents,
}

impl ViewMode {
    pub const ALL: [ViewMode; 3] = [Self::Board, Self::List, Self::Agents];

    /// The option's value in the View control.
    pub fn value(self) -> &'static str {
        match self {
            Self::Board => "board",
            Self::List => "list",
            Self::Agents => "agents",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Board => "Board",
            Self::List => "List",
            Self::Agents => "Agents",
        }
    }

    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.value() == value)
    }
}

/// How the list groups the issues: a panel per milestone, or one table grouped by stage or agent
/// group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grouping {
    #[default]
    Milestone,
    Stage,
    Group,
}

impl Grouping {
    pub const ALL: [Grouping; 3] = [Self::Milestone, Self::Stage, Self::Group];

    /// The option's value in the Group by control.
    pub fn value(self) -> &'static str {
        match self {
            Self::Milestone => "milestone",
            Self::Stage => "stage",
            Self::Group => "group",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Milestone => "Milestone",
            Self::Stage => "Stage",
            Self::Group => "Group",
        }
    }

    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|g| g.value() == value)
    }

    /// The IssueTable grouping, for a single table.
    pub fn table(self) -> Option<GroupBy> {
        match self {
            Self::Milestone => None,
            Self::Stage => Some(GroupBy::Stage),
            Self::Group => Some(GroupBy::Group),
        }
    }
}

/// "53 open in 0.4, 0.5, Backlog": the summary of the one panel that groups by stage or group.
pub fn all_issues_summary(milestones: &[Milestone]) -> String {
    let issues: usize = milestones.iter().map(|m| m.issues.len()).sum();
    let names: Vec<&str> = milestones.iter().map(|m| m.name.as_ref()).collect();
    format!("{issues} open in {}", names.join(", "))
}

/// The tab an issue's pane opens on: Decisions when it has open decisions, else Plan, as the
/// radar page opens it.
pub fn first_tab(detail: Option<&IssueDetail>) -> IssueTab {
    if detail.is_some_and(|d| d.open_decisions() > 0) {
        IssueTab::Decisions
    } else {
        IssueTab::Plan
    }
}

/// The checks a refine compares and sends: each check's done-when and proven-by, trimmed, those
/// with no done-when left out.
fn sent_checks(checks: &[RefineCheck]) -> Vec<(String, String)> {
    checks
        .iter()
        .map(|c| {
            (
                c.done_when.trim().to_string(),
                c.proven_by.trim().to_string(),
            )
        })
        .filter(|(done_when, _)| !done_when.is_empty())
        .collect()
}

/// The `refine` command a Save sends for `issue`, from what the dialog opened with and what the
/// person has typed. The title goes when it differs from the one the dialog opened with, both
/// trimmed; the checks go when they differ as a list of done-when and proven-by. So a title edit
/// alone does not copy the plan's checks, which the dialog opens with, into the person's. With
/// nothing changed a Save sends nothing (`None`), while "Save and send to refiner" (`send`) still
/// sends `refine` with `send` and neither.
pub fn refine_command(
    issue: IssueId,
    opened: (&str, &[RefineCheck]),
    typed: (&str, &[RefineCheck]),
    send: bool,
) -> Option<Command> {
    let title = typed.0.trim();
    let title = (title != opened.0.trim()).then(|| title.to_string());
    let checks = sent_checks(typed.1);
    let checks = (checks != sent_checks(opened.1)).then(|| {
        checks
            .into_iter()
            .map(|(done_when, proven_by)| Check::new(done_when, proven_by))
            .collect()
    });
    (title.is_some() || checks.is_some() || send).then_some(Command::Refine {
        issue,
        title,
        checks,
        send,
    })
}

/// What a Save says when the window shows sample data, with no daemon to send to.
pub const NO_DAEMON: &str = "no daemon to send the refine to: the window shows sample data";

/// What any other command says when the window shows sample data.
pub const SAMPLE_DATA: &str = "no daemon to send it to: the window shows sample data";

/// An issue's RefineDialog while it is open: what it opened with and what is being sent. The
/// dialog keeps the person's edit itself.
pub struct Refining {
    /// The issue's key, as the dialog's title names it.
    pub key: SharedString,
    /// The issue as the daemon's commands name it.
    pub issue: IssueId,
    /// The title and checks the dialog opened with.
    pub opened: (String, Vec<RefineCheck>),
    /// Which button's refine is being answered.
    pub sending: Option<Sending>,
    /// Why the last one was not done: the daemon's refusal word for word, or why the daemon
    /// could not be asked.
    pub not_done: Option<SharedString>,
}

/// Sends a command to the daemon as a person's request: the daemon's text when it did it, or why
/// it was not done, such as its refusal.
pub type Sender = Rc<dyn Fn(Command, &mut App) -> Task<Result<String, String>>>;

/// Maps the daemon's last view for the project a person chose, or the first project for none;
/// `None` when the view lists no projects. The plumbing that reads the daemon sets it.
pub type Source = Rc<dyn Fn(Option<&SharedString>) -> Option<ProjectView>>;

/// What became of a person's stop of an agent: on its way, or why it failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StopState {
    pub pending: bool,
    pub error: Option<SharedString>,
}

/// A hold or resume the person sent: on its way, or which failed and why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HoldState {
    pub pending: Option<HoldCommand>,
    pub failed: Option<HoldCommand>,
    pub error: Option<SharedString>,
}

/// A toast: its message, and its intent, danger for a command the daemon did not do.
#[derive(Clone, Debug, PartialEq)]
struct Toasted {
    message: SharedString,
    intent: Intent,
}

/// What a person asks the daemon to do with an agent from an issue's actions menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    Assign,
    Unassign,
}

/// The view's stage word for a stage, as `move` takes it.
fn word(stage: Stage) -> StageWord {
    match stage {
        Stage::New => StageWord::New,
        Stage::Refining => StageWord::Refining,
        Stage::Ready => StageWord::Ready,
        Stage::Working => StageWord::Working,
        Stage::InReview => StageWord::InReview,
        Stage::Fixing => StageWord::Fixing,
        Stage::WithArbiter => StageWord::Arbitration,
        Stage::Merging => StageWord::Merging,
        Stage::Done => StageWord::Done,
    }
}

/// The Project page: a window's view, holding what it shows and what the person has chosen.
pub struct Project {
    view: ProjectView,
    /// Whether there is no view to draw: the page then draws its notice and nothing else.
    blank: bool,
    /// Whether the page has had a view: the first one opens its first issue.
    opened: bool,
    notice: Option<Notice>,
    /// The notice that a newer build of the app is installed.
    newer_build: Option<Notice>,
    /// The issue open in the pane; none with the pane closed.
    selected: Option<SharedString>,
    mode: ViewMode,
    grouping: Grouping,
    /// The open tab of the pane.
    tab: Option<IssueTab>,
    /// The toast on show.
    toast: Option<Toasted>,
    /// Whether the selected issue's actions menu is open.
    actions_open: bool,
    /// How a command reaches the daemon; none on sample data.
    sender: Option<Sender>,
    /// The focus of the selected issue's actions button.
    actions_focus: Option<FocusHandle>,
    /// The RefineDialog, while it is open.
    refining: Option<Refining>,
    /// AddProjectDialog's screen, answers and what it sent, while it is open.
    adding: Option<AddDraft>,
    /// The issue the pane held before the one it holds now, which closes while the new one opens.
    previous: Option<SharedString>,
    /// The tab the previous issue's pane was on, which it closes on.
    previous_tab: Option<IssueTab>,
    /// When the pane started closing `previous`.
    left_at: Option<Instant>,
    /// The issue and tab the pane drew last.
    drawn: Option<(SharedString, Option<IssueTab>)>,
    /// The project the person chose in SideNav; none until they choose, when the page shows the
    /// first.
    chosen: Option<SharedString>,
    /// Maps the daemon's last view for another project.
    source: Option<Source>,
    /// The left column's width as the person dragged it.
    nav_width: Option<Pixels>,
    /// Whether the left column is folded to the rail.
    nav_collapsed: bool,
    /// The person's stops of agents, by agent id, while on their way or after they failed.
    stops: HashMap<SharedString, StopState>,
    /// The person's last hold or resume.
    hold: HoldState,
    /// The projects and areas the person dragged to another place in SideNav, in order. The
    /// window holds them, for as long as it runs; the daemon does not know of them.
    nav_moves: Vec<NavMove>,
}

/// A project or an area the person dragged to another place in SideNav.
#[derive(Clone, Debug)]
enum NavMove {
    Project(SharedString, SideNavPlace),
    Area(SharedString, Option<SharedString>),
}

impl Project {
    /// A page showing `view`, with the issue `selected` open in the pane.
    pub fn new(view: ProjectView, selected: Option<SharedString>) -> Self {
        let mut page = Self {
            view,
            blank: false,
            opened: true,
            notice: None,
            newer_build: None,
            selected: None,
            mode: ViewMode::List,
            grouping: Grouping::Milestone,
            tab: None,
            toast: None,
            actions_open: false,
            sender: None,
            actions_focus: None,
            refining: None,
            adding: None,
            previous: None,
            previous_tab: None,
            left_at: None,
            drawn: None,
            chosen: None,
            source: None,
            nav_width: None,
            nav_collapsed: false,
            stops: HashMap::new(),
            hold: HoldState::default(),
            nav_moves: Vec::new(),
        };
        if let Some(key) = selected {
            page.select(&key);
        }
        page
    }

    /// A page with no view yet: it draws `notice` alone until [`Project::set_view`] gives it one.
    pub fn blank(notice: Option<Notice>) -> Self {
        let mut page = Self::new(ProjectView::default(), None);
        page.blank = true;
        page.opened = false;
        page.notice = notice;
        page
    }

    /// Replaces what the page shows with `view`, or with nothing for `None`. What the person
    /// chose stays: the issue open in the pane or the pane closed, View, Group by and the tab.
    /// The first view the page gets opens its first issue.
    pub fn set_view(&mut self, view: Option<ProjectView>) {
        self.blank = view.is_none();
        self.view = view.unwrap_or_default();
        if !self.blank && !self.opened {
            self.opened = true;
            let first = self
                .view
                .milestones
                .iter()
                .flat_map(|m| m.issues.iter())
                .map(|i| i.key.clone())
                .next();
            if let Some(key) = first {
                self.select(&key);
            }
        }
    }

    /// The project the person chose in SideNav, if they have chosen one.
    pub fn chosen(&self) -> Option<&SharedString> {
        self.chosen.as_ref()
    }

    /// How the page maps the daemon's last view for another project, or nothing on sample data.
    pub fn set_source(&mut self, source: Option<Source>) {
        self.source = source;
    }

    /// Shows the project `id`, as a click on it in SideNav does: the pane closes, and the page
    /// maps the daemon's last view for it. Returns whether anything changed.
    pub fn choose_project(&mut self, id: &SharedString) -> bool {
        if self.chosen.as_ref() == Some(id) && &self.view.project == id {
            return false;
        }
        self.chosen = Some(id.clone());
        if &self.view.project != id {
            self.close();
            self.actions_open = false;
            if let Some(source) = self.source.clone() {
                let view = source(Some(id));
                self.set_view(view);
            }
        }
        true
    }

    /// Opens the issue the agent `id` is on, as a click on its row in SideNav does, showing the
    /// issue's project first when it is another. Returns whether anything changed.
    pub fn open_agent(&mut self, id: &SharedString) -> bool {
        let on = self
            .view
            .areas
            .iter()
            .flat_map(|a| a.projects.iter())
            .chain(self.view.projects.iter())
            .flat_map(|p| p.groups.iter())
            .flat_map(|g| g.agents.iter())
            .find(|a| &a.id == id)
            .and_then(|a| a.on.clone());
        let Some(issue) = on else {
            return false;
        };
        let project: SharedString = issue
            .split_once('#')
            .map_or(issue.as_ref(), |(p, _)| p)
            .to_string()
            .into();
        let moved = project != self.view.project && self.choose_project(&project);
        self.select(&issue) || moved
    }

    /// The left column's width as the person dragged it.
    pub fn nav_width(&self) -> Option<Pixels> {
        self.nav_width
    }

    pub fn set_nav_width(&mut self, width: Pixels) {
        self.nav_width = Some(width);
    }

    /// Whether the left column is folded to the rail.
    pub fn nav_collapsed(&self) -> bool {
        self.nav_collapsed
    }

    pub fn set_nav_collapsed(&mut self, collapsed: bool) {
        self.nav_collapsed = collapsed;
    }

    /// The person's stop of agent `id`: on its way, or why it failed.
    pub fn stop_state(&self, id: &str) -> Option<&StopState> {
        self.stops.get(id)
    }

    /// The person's last hold or resume.
    pub fn hold_state(&self) -> &HoldState {
        &self.hold
    }

    /// Sends Hold or Resume to the daemon; its button is busy until the answer. Done, the status
    /// row says the new state at once; a refusal that the daemon is already as asked shows that
    /// state; any other failure shows "Not held" or "Not resumed", its reason on hover.
    pub fn send_hold(&mut self, command: HoldCommand, cx: &mut Context<Self>) {
        if self.hold.pending.is_some() {
            return;
        }
        let Some(sender) = self.sender.clone() else {
            self.hold_answered(
                command,
                Err("no daemon to send it to: the window shows sample data".into()),
            );
            return;
        };
        self.hold = HoldState {
            pending: Some(command),
            ..HoldState::default()
        };
        let task = sender(
            match command {
                HoldCommand::Hold => Command::Hold,
                HoldCommand::Resume => Command::Resume,
            },
            cx,
        );
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                page.hold_answered(command, answer);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to a hold or resume.
    pub fn hold_answered(&mut self, command: HoldCommand, answer: Result<String, String>) {
        self.hold = HoldState::default();
        let daemon = &mut self.view.daemon;
        let held = match &answer {
            Ok(_) => command == HoldCommand::Hold,
            Err(why) if why.starts_with("the daemon is already held") => true,
            Err(why) if why.starts_with("the daemon is not held") => false,
            Err(why) => {
                self.hold = HoldState {
                    pending: None,
                    failed: Some(command),
                    error: Some(why.clone().into()),
                };
                return;
            }
        };
        if daemon.held != held {
            daemon.held = held;
            daemon.held_since = None;
            daemon.held_for = held.then(|| "under a minute".into());
        }
    }

    /// Stops agent `id` (`temet-work stop`): the menu closes, its row says "Stopping" until the
    /// daemon answers, then "Stopped by you", or "Not stopped" with the daemon's reason under it.
    pub fn stop_agent(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        self.actions_open = false;
        let Some(sender) = self.sender.clone() else {
            self.stop_answered(
                id,
                Err("no daemon to send it to: the window shows sample data".into()),
            );
            return;
        };
        self.stops.insert(
            id.clone(),
            StopState {
                pending: true,
                error: None,
            },
        );
        let task = sender(
            Command::Stop {
                agent: AgentId::new(id.to_string()),
            },
            cx,
        );
        let id = id.clone();
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                page.stop_answered(&id, answer);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to the stop of agent `id`.
    pub fn stop_answered(&mut self, id: &SharedString, answer: Result<String, String>) {
        match answer {
            Ok(_) => {
                self.stops.remove(id);
                let agents = self
                    .view
                    .areas
                    .iter_mut()
                    .flat_map(|a| a.projects.iter_mut())
                    .chain(self.view.projects.iter_mut())
                    .flat_map(|p| p.groups.iter_mut())
                    .flat_map(|g| g.agents.iter_mut());
                for agent in agents.filter(|a| &a.id == id) {
                    agent.stopped = true;
                }
            }
            Err(why) => {
                self.stops.insert(
                    id.clone(),
                    StopState {
                        pending: false,
                        error: Some(why.into()),
                    },
                );
            }
        }
    }

    /// Lets agents start again on the selected issue (`temet-work start`): the menu closes, and
    /// the answer shows in a toast.
    pub fn start_again(&mut self, key: &SharedString, cx: &mut Context<Self>) {
        self.actions_open = false;
        let Some(issue) = self.view.details.get(key).and_then(|d| d.id.clone()) else {
            return;
        };
        let asked = format!("Start {issue} again");
        self.send(Command::Start { issue }, Some(asked), cx);
    }

    /// SideNav's areas and projects, with each agent's row saying what became of the person's
    /// stop of it.
    fn nav(&self) -> (Vec<SideNavArea>, Vec<SideNavProject>) {
        let mark = |agent: &mut SideNavAgent| {
            if let Some(stop) = self.stops.get(&agent.id) {
                agent.stopping = stop.pending;
                agent.stop_error = stop.error.clone();
            }
        };
        let mut areas = self.view.areas.clone();
        let mut projects = self.view.projects.clone();
        areas
            .iter_mut()
            .flat_map(|a| a.projects.iter_mut())
            .chain(projects.iter_mut())
            .flat_map(|p| p.groups.iter_mut())
            .flat_map(|g| g.agents.iter_mut())
            .for_each(mark);
        for m in &self.nav_moves {
            match m {
                NavMove::Project(id, to) => move_project(&mut areas, &mut projects, id, to),
                NavMove::Area(id, before) => move_area(&mut areas, id, before.as_ref()),
            }
        }
        (areas, projects)
    }

    /// Moves a project in SideNav to where the person dropped it, for as long as the window runs.
    pub fn move_nav_project(&mut self, id: &SharedString, to: &SideNavPlace) {
        self.nav_moves
            .push(NavMove::Project(id.clone(), to.clone()));
    }

    /// Moves an area's card in SideNav before another (last when none), for as long as the
    /// window runs.
    pub fn move_nav_area(&mut self, id: &SharedString, before: Option<&SharedString>) {
        self.nav_moves
            .push(NavMove::Area(id.clone(), before.cloned()));
    }

    /// Sets the notice above the page, or clears it.
    pub fn set_notice(&mut self, notice: Option<Notice>) {
        self.notice = notice;
    }

    /// Sets the notice that a newer build of the app is installed, or clears it.
    pub fn set_newer_build(&mut self, notice: Option<Notice>) {
        self.newer_build = notice;
    }

    /// The notice that a newer build of the app is installed, when there is one.
    pub fn newer_build(&self) -> Option<&Notice> {
        self.newer_build.as_ref()
    }

    /// The notice on show.
    pub fn notice(&self) -> Option<&Notice> {
        self.notice.as_ref()
    }

    /// Whether the page has no view to draw.
    pub fn is_blank(&self) -> bool {
        self.blank
    }

    /// The view the page draws.
    pub fn view(&self) -> &ProjectView {
        &self.view
    }

    /// Opens the issue `key` in the pane, on Decisions when it has open decisions and on Plan
    /// otherwise. Returns whether anything changed.
    pub fn select(&mut self, key: &SharedString) -> bool {
        let tab = Some(first_tab(self.view.details.get(key)));
        if self.selected.as_ref() == Some(key) && self.tab == tab {
            return false;
        }
        self.selected = Some(key.clone());
        self.tab = tab;
        true
    }

    /// Closes the pane.
    pub fn close(&mut self) {
        self.selected = None;
        self.previous = None;
        self.previous_tab = None;
        self.left_at = None;
    }

    /// Notes which issue the pane closes as another opens, once a frame. The one it drew last
    /// closes; a pick made while it is still closing leaves it closing, and an issue picked in
    /// between, which never showed, does not close at all, as `Change` plays it.
    fn note_pane_change(&mut self, cx: &App) {
        let key = self.shown().map(|i| i.key.clone());
        let drawn = self.drawn.as_ref().map(|(k, _)| k.clone());
        if key != drawn {
            let at = motion::now(cx);
            let closing = self.previous.is_some()
                && self
                    .left_at
                    .is_some_and(|t| at.saturating_duration_since(t) < Change::closing(cx));
            if key.is_none() {
                self.previous = None;
                self.previous_tab = None;
                self.left_at = None;
            } else if !closing {
                let (previous, tab) = self.drawn.take().unzip();
                self.previous = previous;
                self.previous_tab = tab.flatten();
                self.left_at = self.previous.as_ref().map(|_| at);
            }
        }
        self.drawn = key.map(|k| (k, self.tab));
    }

    /// The key of the issue open in the pane.
    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    /// The open tab of the pane.
    pub fn tab(&self) -> Option<IssueTab> {
        self.tab
    }

    pub fn set_tab(&mut self, tab: IssueTab) {
        self.tab = Some(tab);
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
    }

    pub fn grouping(&self) -> Grouping {
        self.grouping
    }

    pub fn set_grouping(&mut self, grouping: Grouping) {
        self.grouping = grouping;
    }

    /// Sends the page's commands to the daemon with `sender`.
    pub fn set_sender(
        &mut self,
        sender: impl Fn(Command, &mut App) -> Task<Result<String, String>> + 'static,
    ) {
        self.sender = Some(Rc::new(sender));
    }

    /// Whether the selected issue's actions menu is open.
    pub fn actions_open(&self) -> bool {
        self.actions_open
    }

    /// Opens or closes the selected issue's actions menu.
    pub fn set_actions_open(&mut self, open: bool) {
        self.actions_open = open;
    }

    /// The command that moves the selected issue to `stage`, when the daemon gave its id.
    pub fn move_command(&self, stage: Stage) -> Option<Command> {
        self.move_command_for(self.selected.as_ref()?, stage)
    }

    /// The command that moves the issue `key` to `stage`, when the daemon gave its id.
    pub fn move_command_for(&self, key: &SharedString, stage: Stage) -> Option<Command> {
        let issue = self.view.details.get(key)?.id.clone()?;
        Some(Command::Move {
            issue,
            stage: word(stage),
        })
    }

    /// Sends `command` with the page's sender and shows the answer with [`Project::sent`];
    /// `asked` names the request in a refusal, as in "Assign reviewer-4 to watch#12: ...".
    fn send(&mut self, command: Command, asked: Option<String>, cx: &mut Context<Self>) {
        let prefix = move |why: String| match &asked {
            Some(asked) => format!("{asked}: {why}"),
            None => why,
        };
        let Some(sender) = self.sender.clone() else {
            self.sent(Err(prefix(SAMPLE_DATA.into())));
            return;
        };
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await.map_err(prefix);
            page.update(cx, |page, cx| {
                page.sent(answer);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Moves the selected issue to `stage`: the menu closes, and the command goes to the daemon.
    /// Its answer shows in a toast: the new stage and any pull request left open, or in a danger
    /// toast why it was not done. An accepted move shows in the issue's stage from the next view.
    pub fn move_to(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if let Some(key) = self.selected.clone() {
            self.move_issue(&key, stage, cx);
        }
    }

    /// Moves the issue `key` to `stage`, from its card's drag or menu or the pane's menu, as
    /// [`Project::move_to`] does for the selected issue.
    pub fn move_issue(&mut self, key: &SharedString, stage: Stage, cx: &mut Context<Self>) {
        self.actions_open = false;
        if let Some(command) = self.move_command_for(key, stage) {
            self.send(command, None, cx);
        }
    }

    /// The command that assigns `agent` to the selected issue, or unassigns it, when the daemon
    /// gave the issue's id.
    pub fn agent_command(&self, verb: Verb, agent: &str) -> Option<Command> {
        self.agent_command_for(self.selected.as_ref()?, verb, agent)
    }

    /// The command that assigns `agent` to the issue `key`, or unassigns it, when the daemon gave
    /// the issue's id.
    pub fn agent_command_for(
        &self,
        key: &SharedString,
        verb: Verb,
        agent: &str,
    ) -> Option<Command> {
        let issue = self.view.details.get(key)?.id.clone()?;
        let agent = AgentId::new(agent);
        Some(match verb {
            Verb::Assign => Command::Assign { issue, agent },
            Verb::Unassign => Command::Unassign { issue, agent },
        })
    }

    /// Assigns `agent` to the selected issue, or unassigns it: the menu closes, and the command
    /// goes to the daemon. Its answer shows in a toast, as a move's does; a refusal shows in a
    /// danger toast that names what was asked: "Assign reviewer-4 to watch#12: ...".
    pub fn send_agent(&mut self, verb: Verb, agent: &str, cx: &mut Context<Self>) {
        if let Some(key) = self.selected.clone() {
            self.send_agent_for(&key, verb, agent, cx);
        }
    }

    /// Assigns `agent` to the issue `key`, or unassigns it, from its card's menu, an agent
    /// dropped on its card or the pane's menu, as [`Project::send_agent`] does for the selected
    /// issue.
    pub fn send_agent_for(
        &mut self,
        key: &SharedString,
        verb: Verb,
        agent: &str,
        cx: &mut Context<Self>,
    ) {
        self.actions_open = false;
        let Some(command) = self.agent_command_for(key, verb, agent) else {
            return;
        };
        let asked = match &command {
            Command::Assign { issue, agent } => format!("Assign {agent} to {issue}"),
            Command::Unassign { issue, agent } => format!("Unassign {agent} from {issue}"),
            _ => String::new(),
        };
        self.send(command, Some(asked), cx);
    }

    /// Shows the daemon's answer to a command: its text in the page's toast, or why it was not
    /// done in a danger toast.
    pub fn sent(&mut self, answer: Result<String, String>) {
        self.toast = Some(match answer {
            Ok(text) => Toasted {
                message: text.into(),
                intent: Intent::None,
            },
            Err(why) => Toasted {
                message: why.into(),
                intent: Intent::Danger,
            },
        });
    }

    /// Takes the toast away.
    pub fn dismiss_toast(&mut self) {
        self.toast = None;
    }

    /// The message of the toast on show.
    pub fn toast(&self) -> Option<&SharedString> {
        self.toast.as_ref().map(|t| &t.message)
    }

    /// The intent of the toast on show: danger for a command the daemon did not do.
    pub fn toast_intent(&self) -> Option<Intent> {
        self.toast.as_ref().map(|t| t.intent)
    }

    /// The RefineDialog, while it is open.
    pub fn refining(&self) -> Option<&Refining> {
        self.refining.as_ref()
    }

    /// The focus of the selected issue's actions button.
    pub fn actions_focus(&mut self, cx: &mut App) -> FocusHandle {
        self.actions_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Opens RefineDialog for the issue `key`, with its title, and the person's checks when it
    /// has any, else its plan's. The actions menu closes. Nothing opens for an issue the daemon
    /// gave no id.
    pub fn open_refine(&mut self, key: &SharedString) {
        self.actions_open = false;
        let Some(issue) = self
            .view
            .milestones
            .iter()
            .flat_map(|m| m.issues.iter())
            .find(|i| &i.key == key)
        else {
            return;
        };
        let Some(detail) = self.view.details.get(key) else {
            return;
        };
        let Some(id) = detail.id.clone() else {
            return;
        };
        let checks: Vec<RefineCheck> = if detail.person_checks.is_empty() {
            detail
                .plan
                .iter()
                .flat_map(|p| p.checks.iter())
                .map(|c| RefineCheck::new(c.done_when.clone(), c.proven_by.clone()))
                .collect()
        } else {
            detail.person_checks.clone()
        };
        self.refining = Some(Refining {
            key: key.clone(),
            issue: id,
            opened: (issue.title.to_string(), checks),
            sending: None,
            not_done: None,
        });
    }

    /// Closes RefineDialog without saving, unless what it sent is being answered; the focus goes
    /// back to the actions button.
    pub fn close_refine(&mut self, window: &mut Window, cx: &mut App) {
        if self.refining.as_ref().is_some_and(|r| r.sending.is_some()) {
            return;
        }
        self.refining = None;
        let focus = self.actions_focus(cx);
        window.focus(&focus, cx);
    }

    /// Shows `why` in the open dialog, as a refused refine leaves it; for drawing that state
    /// without a daemon.
    pub fn set_refine_not_done(&mut self, why: impl Into<SharedString>) {
        if let Some(r) = &mut self.refining {
            r.not_done = Some(why.into());
        }
    }

    /// Save, or "Save and send to refiner" with `send`, of `title` and `checks` as the person
    /// left them: sends what changed as a person's `refine` with the page's sender, and keeps the
    /// buttons busy until the answer. Done closes the dialog and puts the focus back on the
    /// actions button; a refusal or a failure shows its reason in the dialog, which keeps the
    /// edit. With nothing to send, the dialog closes.
    pub fn save_refine(
        &mut self,
        title: &str,
        checks: &[RefineCheck],
        send: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(r) = &self.refining else {
            return;
        };
        if r.sending.is_some() || title.trim().is_empty() {
            return;
        }
        let command = refine_command(
            r.issue.clone(),
            (&r.opened.0, &r.opened.1),
            (title, checks),
            send,
        );
        let Some(command) = command else {
            self.close_refine(window, cx);
            return;
        };
        let Some(sender) = self.sender.clone() else {
            self.set_refine_not_done(NO_DAEMON);
            return;
        };
        if let Some(r) = &mut self.refining {
            r.sending = Some(if send {
                Sending::SaveAndSend
            } else {
                Sending::Save
            });
            r.not_done = None;
        }
        let task = sender(command, cx);
        cx.spawn_in(window, async move |page, cx| {
            let answer = task.await;
            page.update_in(cx, |page, window, cx| {
                page.refine_answered(answer, window, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to the refine the open dialog sent.
    fn refine_answered(
        &mut self,
        answer: Result<String, String>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(r) = &mut self.refining else {
            return;
        };
        r.sending = None;
        match answer {
            Ok(_) => self.close_refine(window, cx),
            Err(why) => r.not_done = Some(why.into()),
        }
    }

    /// Opens AddProjectDialog on its first screen, empty.
    pub fn open_add(&mut self) {
        self.adding = Some(AddDraft::default());
    }

    /// AddProjectDialog's screen, answers and what it sent, while it is open.
    pub fn adding(&self) -> Option<&AddDraft> {
        self.adding.as_ref()
    }

    /// Shows AddProjectDialog as `draft` has it, or closes it with none: for drawing a screen
    /// without a daemon.
    pub fn set_adding(&mut self, draft: Option<AddDraft>) {
        self.adding = draft;
    }

    /// Acts on a press or an edit in AddProjectDialog. Read sends `read_repo` for the source as
    /// typed; Next moves from the source to the questions once the source is read, and from the
    /// questions sends `add_project` with `print` once every needed answer reads; Add sends
    /// `add_project`. Back keeps the answers. Nothing is sent, and the dialog does not close,
    /// while an answer is awaited.
    pub fn add_event(&mut self, event: &AddEvent, cx: &mut Context<Self>) {
        let groups = self.view.group_ids.clone();
        let Some(d) = &mut self.adding else {
            return;
        };
        let busy = d.sending.is_some();
        let send = match event {
            AddEvent::Source(text) => {
                d.source = text.clone();
                None
            }
            AddEvent::Answer(flag, text) => {
                d.answers.insert(*flag, text.clone());
                None
            }
            _ if busy => None,
            AddEvent::Close => {
                self.adding = None;
                None
            }
            AddEvent::Back => {
                d.not_done = None;
                d.screen = match d.screen {
                    AddScreen::Files => {
                        d.files = None;
                        AddScreen::Questions
                    }
                    _ => AddScreen::Source,
                };
                None
            }
            AddEvent::Read => {
                let source = d.source.trim().to_string();
                (!source.is_empty())
                    .then_some((AddSending::Read, Command::ReadRepo { source, path: None }))
            }
            AddEvent::Next if d.screen == AddScreen::Source => {
                if d.says().is_some() {
                    d.screen = AddScreen::Questions;
                    d.not_done = None;
                }
                None
            }
            AddEvent::Next if d.screen == AddScreen::Questions => {
                let says = d.says().cloned().unwrap_or_default();
                let asked = add_project_dialog::asked(&says, &d.answers, &groups);
                add_project_dialog::answers(&d.source, &asked, &d.answers).map(|answers| {
                    (
                        AddSending::Print,
                        Command::AddProject {
                            answers,
                            print: true,
                        },
                    )
                })
            }
            AddEvent::Add if d.files.is_some() && d.done.is_none() => {
                let says = d.says().cloned().unwrap_or_default();
                let asked = add_project_dialog::asked(&says, &d.answers, &groups);
                add_project_dialog::answers(&d.source, &asked, &d.answers).map(|answers| {
                    (
                        AddSending::Add,
                        Command::AddProject {
                            answers,
                            print: false,
                        },
                    )
                })
            }
            AddEvent::Next | AddEvent::Add => None,
        };
        if let Some((sending, command)) = send {
            self.add_send(sending, command, cx);
        }
    }

    /// Sends what AddProjectDialog asked for with the page's sender; its button is busy until the
    /// answer.
    fn add_send(&mut self, sending: AddSending, command: Command, cx: &mut Context<Self>) {
        let Some(d) = &mut self.adding else {
            return;
        };
        let Some(sender) = self.sender.clone() else {
            d.not_done = Some(SAMPLE_DATA.into());
            return;
        };
        d.sending = Some(sending);
        d.not_done = None;
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                page.add_answered(sending, answer);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to what AddProjectDialog sent. A read lists what the repository says
    /// and fills the id it gives, unless the person typed another; the print shows both files on
    /// the last screen; Add's answer shows what it did. A refusal shows in the dialog.
    fn add_answered(&mut self, sending: AddSending, answer: Result<String, String>) {
        let Some(d) = &mut self.adding else {
            return;
        };
        d.sending = None;
        let text = match answer {
            Ok(text) => text,
            Err(why) => {
                // A refusal of Add that names a question goes back to it, marked.
                if sending == AddSending::Add && !add_project_dialog::named(&why).is_empty() {
                    d.screen = AddScreen::Questions;
                    d.files = None;
                }
                d.not_done = Some(why.into());
                return;
            }
        };
        match sending {
            AddSending::Read => {
                match serde_json::from_str::<temet_work_core::files::RepoSays>(&text) {
                    // Its id is the repository's, as `temet-work add` takes it.
                    Ok(says) => d.read = Some((d.source.trim().to_string().into(), says)),
                    Err(e) => d.not_done = Some(format!("can't read the reply: {e}").into()),
                }
            }
            AddSending::Print => {
                d.files = Some(text.into());
                d.screen = AddScreen::Files;
            }
            AddSending::Add => d.done = Some(text.into()),
        }
    }

    /// The issue open in the pane, with its milestone's row, when the view lists it.
    fn shown(&self) -> Option<&IssueSummary> {
        self.summary(self.selected.as_ref()?)
    }

    /// The issue `key`'s row, when the view lists it.
    fn summary(&self, key: &SharedString) -> Option<&IssueSummary> {
        self.view
            .milestones
            .iter()
            .flat_map(|m| m.issues.iter())
            .find(|i| &i.key == key)
    }
}

/// The actions menu for the issue `key` at `stage`, the same behind the pane's actions button and
/// a card's: Refine, then Move to, Assign and Unassign, each sending its command for that issue.
/// They need the issue's id from the daemon, so there is no menu without it; Move to, Assign and
/// Unassign offer what the daemon takes, and are left out with nothing to offer. A card's menu
/// closes with `dismiss` once an item has done its work.
fn actions_for(
    page: &WeakEntity<Project>,
    key: &SharedString,
    stage: Stage,
    detail: &IssueDetail,
    dismiss: Option<Dismiss>,
) -> Option<IssueActions> {
    detail.id.as_ref()?;
    let done = move |window: &mut Window, cx: &mut App| {
        if let Some(dismiss) = &dismiss {
            dismiss(window, cx);
        }
    };
    let refine_page = page.clone();
    let refine_key = key.clone();
    let refine_done = done.clone();
    let mut actions =
        IssueActions::new(stage).on_refine(move |window: &mut Window, cx: &mut App| {
            refine_done(window, cx);
            refine_page
                .update(cx, |p, cx| {
                    p.open_refine(&refine_key);
                    cx.notify();
                })
                .ok();
        });
    if !detail.moves.is_empty() {
        let page = page.clone();
        let key = key.clone();
        let done = done.clone();
        actions = actions.move_to(detail.moves.clone()).on_move(
            move |stage, window: &mut Window, cx: &mut App| {
                done(window, cx);
                page.update(cx, |p, cx| {
                    p.move_issue(&key, stage, cx);
                    cx.notify();
                })
                .ok();
            },
        );
    }
    actions = stop_and_start(actions, key, detail, page, &done);
    for (verb, agents) in [
        (Verb::Assign, detail.assignable.clone()),
        (Verb::Unassign, detail.assigned.clone()),
    ] {
        let page = page.clone();
        let key = key.clone();
        let done = done.clone();
        let handler = move |agent: &SharedString, window: &mut Window, cx: &mut App| {
            done(window, cx);
            page.update(cx, |p, cx| {
                p.send_agent_for(&key, verb, agent, cx);
                cx.notify();
            })
            .ok();
        };
        actions = match verb {
            Verb::Assign => actions.assignable(agents).on_assign(handler),
            Verb::Unassign => actions.assigned(agents).on_unassign(handler),
        };
    }
    Some(actions)
}

/// Opens a web address in the person's browser, unless the app runs sandboxed, as it does under
/// cargo's tests (`TEMET_WORK_SANDBOX`).
fn open_url(url: &str, cx: &mut App) {
    if std::env::var_os("TEMET_WORK_SANDBOX").is_some_and(|v| !v.is_empty()) {
        return;
    }
    cx.open_url(url);
}

/// Stop, with the agents on the issue `key`, and Start again while a person's stop holds it, on
/// its actions menu; `done` closes a card's menu once the item has done its work.
fn stop_and_start(
    actions: IssueActions,
    key: &SharedString,
    detail: &IssueDetail,
    page: &WeakEntity<Project>,
    done: &(impl Fn(&mut Window, &mut App) + Clone + 'static),
) -> IssueActions {
    let stop = page.clone();
    let stop_done = done.clone();
    let mut actions = actions.on_stop(
        move |agent: &SharedString, window: &mut Window, cx: &mut App| {
            stop_done(window, cx);
            stop.update(cx, |p, cx| {
                p.stop_agent(agent, cx);
                cx.notify();
            })
            .ok();
        },
    );
    if detail.stopped.is_some() {
        let start = page.clone();
        let key = key.clone();
        let done = done.clone();
        actions = actions.on_start_again(move |window: &mut Window, cx: &mut App| {
            done(window, cx);
            start
                .update(cx, |p, cx| {
                    p.start_again(&key, cx);
                    cx.notify();
                })
                .ok();
        });
    }
    actions
}

impl Project {
    /// The frame, with `nav` in the left column at the width the person left it.
    fn shell(&self, nav: SideNav, page: &gpui::WeakEntity<Project>) -> AppShell {
        let width = page.clone();
        let fold = page.clone();
        AppShell::new(nav)
            .nav_width(self.nav_width)
            .nav_collapsed(self.nav_collapsed)
            .on_nav_width_change(move |w, _: &mut Window, cx: &mut App| {
                width
                    .update(cx, |p, cx| {
                        p.set_nav_width(w);
                        cx.notify();
                    })
                    .ok();
            })
            .on_nav_collapsed_change(move |collapsed, _: &mut Window, cx: &mut App| {
                fold.update(cx, |p, cx| {
                    p.set_nav_collapsed(collapsed);
                    cx.notify();
                })
                .ok();
            })
    }

    /// The status row: the daemon's hold and how many agents run.
    fn status_bar(&self, page: &gpui::WeakEntity<Project>) -> StatusBar {
        let d = &self.view.daemon;
        let answering = d.answering && !self.blank;
        let press = |command: HoldCommand| {
            let page = page.clone();
            move |_: &mut Window, cx: &mut App| {
                page.update(cx, |p, cx| {
                    p.send_hold(command, cx);
                    cx.notify();
                })
                .ok();
            }
        };
        let hold = HoldControl::new(d.held)
            .held_since(d.held_since.clone())
            .held_for(d.held_for.clone())
            .answering(answering)
            .pending(self.hold.pending)
            .failed(self.hold.failed)
            .error(self.hold.error.clone())
            .on_hold(press(HoldCommand::Hold))
            .on_resume(press(HoldCommand::Resume));
        let mut start = vec![hold.into_any_element()];
        if answering {
            start.push(SharedString::from(d.agents_line()).into_any_element());
        }
        StatusBar::new().start(start)
    }

    /// AddProjectDialog, while it is open, with the groups the view lists.
    fn add_dialog(&self, page: &gpui::WeakEntity<Project>) -> Option<AddProjectDialog> {
        let draft = self.adding.clone()?;
        let page = page.clone();
        Some(
            AddProjectDialog::new(draft)
                .groups(self.view.group_ids.clone())
                .is_open(true)
                .on_event(move |event: &AddEvent, _: &mut Window, cx: &mut App| {
                    page.update(cx, |p, cx| {
                        p.add_event(event, cx);
                        cx.notify();
                    })
                    .ok();
                }),
        )
    }
}

impl Render for Project {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.note_pane_change(cx);
        let page = cx.entity().downgrade();
        let actions_focus = self.actions_focus(cx);
        let open = {
            let page = page.clone();
            move |key: &SharedString, _: &mut Window, cx: &mut App| {
                page.update(cx, |page, cx| {
                    if page.select(key) {
                        cx.notify();
                    }
                })
                .ok();
            }
        };
        let on_mode = {
            let page = page.clone();
            move |value: &SharedString, _: &mut Window, cx: &mut App| {
                if let Some(mode) = ViewMode::from_value(value) {
                    page.update(cx, |page, cx| {
                        page.set_mode(mode);
                        cx.notify();
                    })
                    .ok();
                }
            }
        };
        let on_group = {
            let page = page.clone();
            move |value: &SharedString, _: &mut Window, cx: &mut App| {
                if let Some(grouping) = Grouping::from_value(value) {
                    page.update(cx, |page, cx| {
                        page.set_grouping(grouping);
                        cx.notify();
                    })
                    .ok();
                }
            }
        };
        let on_tab = {
            let page = page.clone();
            move |tab: IssueTab, _: &mut Window, cx: &mut App| {
                page.update(cx, |page, cx| {
                    page.set_tab(tab);
                    cx.notify();
                })
                .ok();
            }
        };
        let on_close = {
            let page = page.clone();
            move |_: &mut Window, cx: &mut App| {
                page.update(cx, |page, cx| {
                    page.close();
                    cx.notify();
                })
                .ok();
            }
        };

        let view = &self.view;
        let selected = self.selected.clone();
        let notice: Vec<Callout> = [&self.newer_build, &self.notice]
            .into_iter()
            .flatten()
            .map(|n| {
                let mut callout = Callout::new().intent(n.intent).title(n.title.clone());
                for line in &n.lines {
                    callout = callout.child(line.clone());
                }
                callout
            })
            .collect();
        let status = self.status_bar(&page);
        let open_add = {
            let page = page.clone();
            move |_: &mut Window, cx: &mut App| {
                page.update(cx, |p, cx| {
                    p.open_add();
                    cx.notify();
                })
                .ok();
            }
        };
        let add = self.add_dialog(&page);
        if self.blank {
            return self
                .shell(
                    SideNav::new(Vec::new())
                        .product("temet-work")
                        .on_add_project(open_add),
                    &page,
                )
                .status(status)
                .children(notice)
                .children(add)
                .into_any_element();
        }

        let (areas, projects) = self.nav();
        let nav = {
            let choose = page.clone();
            let agent = page.clone();
            let collapse = page.clone();
            let move_project = page.clone();
            let move_area = page.clone();
            SideNav::new(areas)
                .product("temet-work")
                .projects(projects)
                .selected(view.project.clone())
                // The pane's facts panel has the hue edge while it is open: one panel has it.
                .here(self.shown().is_none())
                .draggable_agents(true)
                .collapsed(self.nav_collapsed)
                .on_add_project(open_add)
                .on_select(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                    choose
                        .update(cx, |p, cx| {
                            if p.choose_project(id) {
                                cx.notify();
                            }
                        })
                        .ok();
                })
                .on_select_agent(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                    agent
                        .update(cx, |p, cx| {
                            if p.open_agent(id) {
                                cx.notify();
                            }
                        })
                        .ok();
                })
                .on_collapsed_change(move |collapsed, _: &mut Window, cx: &mut App| {
                    collapse
                        .update(cx, |p, cx| {
                            p.set_nav_collapsed(collapsed);
                            cx.notify();
                        })
                        .ok();
                })
                .on_move_project(
                    move |id: &SharedString, to: &SideNavPlace, _: &mut Window, cx: &mut App| {
                        move_project
                            .update(cx, |p, cx| {
                                p.move_nav_project(id, to);
                                cx.notify();
                            })
                            .ok();
                    },
                )
                .on_move_area(
                    move |id: &SharedString,
                          before: Option<&SharedString>,
                          _: &mut Window,
                          cx: &mut App| {
                        move_area
                            .update(cx, |p, cx| {
                                p.move_nav_area(id, before);
                                cx.notify();
                            })
                            .ok();
                    },
                )
        };

        let control = |id: &'static str, options: Vec<SegmentedControlOption>, value| {
            SegmentedControl::new(id, options)
                .intent(Intent::Primary)
                .value(value)
        };
        let mut actions = vec![
            control(
                "view",
                ViewMode::ALL
                    .into_iter()
                    .map(|v| SegmentedControlOption {
                        label: v.label().into(),
                        value: v.value().into(),
                    })
                    .collect(),
                self.mode.value(),
            )
            .on_value_change(on_mode)
            .into_any_element(),
        ];
        if self.mode == ViewMode::List {
            actions.push(
                Text::new(TextRole::Muted)
                    .child("Group by")
                    .into_any_element(),
            );
            actions.push(
                control(
                    "group-by",
                    Grouping::ALL
                        .into_iter()
                        .map(|g| SegmentedControlOption {
                            label: g.label().into(),
                            value: g.value().into(),
                        })
                        .collect(),
                    self.grouping.value(),
                )
                .on_value_change(on_group)
                .into_any_element(),
            );
        }
        let header = PageHeader::new(view.title.clone())
            .facts(view.facts.clone())
            .actions_label("View")
            .actions(actions);
        let board = self.mode == ViewMode::Board;
        let mut shell = self
            .shell(nav, &page)
            .status(status)
            .side_over(board)
            .children(notice)
            .child(header)
            // With no problem the list draws nothing, and takes no room between the head and the
            // issues either.
            .children((!view.problems.is_empty()).then(|| ProblemList::new(view.problems.clone())));
        if board {
            // A card's drag, an agent dropped on it and its menu send the same commands as the
            // pane's menu, for the card's issue.
            let moving = page.clone();
            let assigning = page.clone();
            let menus = page.clone();
            shell = shell.wide_child(
                StageBoard::new("board", view.lanes.clone())
                    .selected(selected.clone())
                    .pane_over(self.shown().is_some())
                    .on_open(open.clone())
                    .on_move(move |key, stage, _: &mut Window, cx: &mut App| {
                        moving
                            .update(cx, |p, cx| {
                                p.move_issue(key, stage, cx);
                                cx.notify();
                            })
                            .ok();
                    })
                    .on_assign(move |agent, key, _: &mut Window, cx: &mut App| {
                        assigning
                            .update(cx, |p, cx| {
                                p.send_agent_for(key, Verb::Assign, agent, cx);
                                cx.notify();
                            })
                            .ok();
                    })
                    .menu(move |issue, dismiss, _: &mut Window, cx: &mut App| {
                        let page = menus.upgrade()?;
                        let detail = page.read(cx).view.details.get(&issue.key)?.clone();
                        actions_for(&menus, &issue.key, issue.stage, &detail, Some(dismiss))
                            .map(IntoElement::into_any_element)
                    }),
            );
        } else if self.mode == ViewMode::Agents {
            // One row per live agent, as wide as the main column; a click opens its issue.
            let agent = page.clone();
            shell = shell.child(GroupList::new(view.groups.clone()).on_select_agent(
                move |id: &SharedString, _: &mut Window, cx: &mut App| {
                    agent
                        .update(cx, |p, cx| {
                            if p.open_agent(id) {
                                cx.notify();
                            }
                        })
                        .ok();
                },
            ));
        } else {
            // Every table takes the width of the longest key on the page, so their Key columns
            // line up.
            let key_width = key_column(view.milestones.iter().flat_map(|m| &m.issues), cx);
            match self.grouping.table() {
                None => {
                    for m in &view.milestones {
                        let mut panel = MilestonePanel::new(m.name.clone())
                            .done(m.done)
                            .total(m.total)
                            .note(m.note.clone());
                        if let Some(due) = &m.due {
                            panel = panel.due(due.clone());
                        }
                        let table = IssueTable::new(
                            SharedString::from(format!("issues-{}", m.name)),
                            m.issues.clone(),
                        )
                        .key_width(key_width)
                        .selected(selected.clone())
                        .on_select(open.clone())
                        // The agents and their issues are the left column's to show.
                        .show_agent(false);
                        shell = shell.child(panel.child(table));
                    }
                }
                Some(by) => {
                    let all: Vec<IssueSummary> = view
                        .milestones
                        .iter()
                        .flat_map(|m| m.issues.clone())
                        .collect();
                    let mut panel = MilestonePanel::new("All issues")
                        .summary(all_issues_summary(&view.milestones));
                    // With no issues at all the panel says so, as an empty milestone does.
                    if all.is_empty() {
                        panel = panel.total(0);
                    }
                    let table = IssueTable::new("issues-all", all)
                        .key_width(key_width)
                        .group_by(by)
                        .show_milestone(true)
                        .selected(selected.clone())
                        .on_select(open.clone())
                        .show_agent(false);
                    shell = shell.child(panel.child(table));
                }
            }
        }

        // The pane for an issue, open on `tab`.
        let actions_open = self.actions_open;
        // `live` is false for the pane closing as another opens: it shows what it held, and its
        // buttons do nothing.
        let pane_for = |issue: &IssueSummary, tab: Option<IssueTab>, live: bool| {
            let detail = view.details.get(&issue.key).cloned().unwrap_or_default();
            let actions = live
                .then(|| actions_for(&page, &issue.key, issue.stage, &detail, None))
                .flatten();
            let facts = detail
                .facts
                .iter()
                .map(|fact| match &fact.value {
                    FactValue::Text(text) => PropertyItem::new(fact.label.clone(), text.clone()),
                    FactValue::Keys(keys) => PropertyItem::links(
                        fact.label.clone(),
                        keys.iter()
                            .map(|key| {
                                let open = open.clone();
                                let to = key.clone();
                                PropertyLink::new(format!("waits-for-{key}"), key.clone())
                                    .mono(true)
                                    .on_click(move |window, cx| open(&to, window, cx))
                            })
                            .collect(),
                    ),
                    FactValue::Pull { number, checks } => {
                        let mut set = vec![format!("#{number}").into_any_element()];
                        if let Some(passed) = checks {
                            let (status, words) = if *passed {
                                (Status::Passed, "Checks passed")
                            } else {
                                (Status::Failed, "Checks failed")
                            };
                            set.push(StatusTag::new(status).children(words).into_any_element());
                        }
                        PropertyItem::set(fact.label.clone(), set)
                    }
                    FactValue::Link { text, url: None } => {
                        PropertyItem::new(fact.label.clone(), text.clone())
                    }
                    FactValue::Link {
                        text,
                        url: Some(url),
                    } => {
                        let url = url.clone();
                        PropertyItem::links(
                            fact.label.clone(),
                            vec![
                                PropertyLink::new("tracker", text.clone())
                                    .on_click(move |_, cx| open_url(&url, cx)),
                            ],
                        )
                    }
                })
                .collect();
            let mut pane = IssuePane::new(issue.key.clone(), issue.title.clone(), issue.stage)
                .round(Some(detail.round))
                .here(true)
                .facts(facts)
                // The pull request is a fact here, as the radar page has it, not a tab.
                .plan(detail.plan)
                .rounds(detail.rounds)
                .decisions(detail.decisions);
            if live {
                pane = pane
                    .on_tab_change(on_tab.clone())
                    .on_close(on_close.clone());
            }
            if let Some(tab) = tab {
                pane = pane.tab(tab);
            }
            if let Some(actions) = actions {
                let page = page.clone();
                pane = pane
                    .actions(actions)
                    .actions_focus(&actions_focus)
                    .actions_open(actions_open)
                    .on_actions(move |open, _: &mut Window, cx: &mut App| {
                        page.update(cx, |p, cx| {
                            p.set_actions_open(open);
                            cx.notify();
                        })
                        .ok();
                    });
            }
            pane
        };
        if let Some(issue) = self.shown() {
            let pane = pane_for(issue, self.tab, true);
            // Another issue picked changes what the open pane holds; the pane stays where it is.
            let mut change = Change::new("pane-change", issue.key.clone(), pane);
            if let Some(before) = self.previous.as_ref().and_then(|key| self.summary(key)) {
                let tab = self
                    .previous_tab
                    .or_else(|| Some(first_tab(view.details.get(&before.key))));
                change = change.before(before.key.clone(), pane_for(before, tab, false));
            }
            shell = shell.side_fit(change);
        }

        let mut toaster = OverlayToaster::new();
        if let Some(toast) = &self.toast {
            // The page's own toast has the Notifications icon and no intent; a command the daemon
            // did not do is a danger toast with a warning.
            let icon = match toast.intent {
                Intent::Danger => IconName::WarningSign,
                _ => IconName::Notifications,
            };
            let page = page.clone();
            toaster = toaster.child(
                Toast::new(toast.message.clone())
                    .icon(icon)
                    .intent(toast.intent)
                    .on_dismiss(move |_: &mut Window, cx: &mut App| {
                        page.update(cx, |p, cx| {
                            p.dismiss_toast();
                            cx.notify();
                        })
                        .ok();
                    }),
            );
        }
        let refine = self.refining.as_ref().map(|r| {
            let close_page = page.clone();
            let save_page = page.clone();
            RefineDialog::new(
                SharedString::from(format!("refine-{}", r.key)),
                r.key.clone(),
                r.opened.0.clone(),
                r.opened.1.clone(),
            )
            .is_open(true)
            .sending(r.sending)
            .not_done(r.not_done.clone())
            .on_close(move |window: &mut Window, cx: &mut App| {
                close_page
                    .update(cx, |p, cx| {
                        p.close_refine(window, cx);
                        cx.notify();
                    })
                    .ok();
            })
            .on_save(
                move |title: &SharedString,
                      checks: &[RefineCheck],
                      send: bool,
                      window: &mut Window,
                      cx: &mut App| {
                    save_page
                        .update(cx, |p, cx| {
                            p.save_refine(title, checks, send, window, cx);
                            cx.notify();
                        })
                        .ok();
                },
            )
        });
        shell
            .children(refine)
            .children(add)
            .child(toaster)
            .into_any_element()
    }
}
