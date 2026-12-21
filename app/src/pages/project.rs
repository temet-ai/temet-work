//! Project: one project's page, with SideNav at the left, the page head with the problems' count,
//! and the issues as a board or a list in the middle, the issue open in the pane at the right,
//! and the status row. The pane's actions menu and Add project send the daemon a person's requests.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, InteractiveElement as _,
    IntoElement, ParentElement, Pixels, Point, Render, SharedString, Styled, Task, WeakEntity,
    Window,
};
use temet_work_view::Command;
use temet_work_view::follow::Followed;
use temet_work_view::ids::{AgentId, IssueId, ProjectId};
use temet_work_view::machine::{MachineChange, MachineView};
use temet_work_view::milestone_run::MilestoneRun;
use temet_work_view::milestone_run::RunState;
use temet_work_view::model::Check;
use temet_work_view::view::StageWord;

use crate::components::Intent;
use crate::components::controls::run_button::{RunButton, RunLook, RunSize};
use crate::components::controls::segmented_control::{SegmentedControl, SegmentedControlOption};
use crate::components::feedback::{OverlayToaster, Toast};
use crate::components::labels::icon::IconName;
use crate::components::labels::run_dots::RunDots;
use crate::components::labels::run_squares::RunSquares;
use crate::components::labels::stage_tag::Stage;
use crate::components::labels::status_tag::Status;
use crate::components::lists::issue_line::{IssueLine, Moving, ROW_HEIGHT};
use crate::components::lists::work_line::{WorkFacts, WorkLine};
use crate::components::motion::{self, Change, Places, clock};
use crate::components::nav::bracket::Piece;
use crate::components::nav::drag::{Half, drag_hook, drop_hook};
use crate::components::nav::project_colour::ProjectColour;
use crate::components::surfaces::app_shell::AppShell;
use crate::components::surfaces::milestone_card::MilestoneCard;
use crate::components::surfaces::status_bar::StatusBar;
use crate::composites::board::stage_board::{
    BoardColumn, BoardIssue, BoardLane, StageBoard, board_card,
};
use crate::composites::daemon::connection_notice::{ConnectionNotice, OnAction};
pub use crate::composites::daemon::connection_notice::{Notice, NoticeAction};
use crate::composites::daemon::daemons_dialog::DaemonsEvent;
use crate::composites::daemon::hold_control::{HoldCommand, HoldControl};
use crate::composites::daemon::problem_list::Problem;
use crate::composites::daemon::status_items::{self, StatusData, StatusLights};
use crate::composites::daemon::world_line::WorldFacts;
use crate::composites::decisions::work_row::WorkRowFacts;
use crate::composites::issues::issue_actions::{IssueActions, IssueActionsAgent};
use crate::composites::issues::issue_card::Dismiss;
use crate::composites::issues::issue_pane::{
    IssueDecision, IssuePane, IssuePlan, IssuePullRequest,
};
use crate::composites::issues::issue_table::{
    GroupBy, IssueSummary, IssueTable, OnSelect, RowTable, issue_row, key_column,
};
use crate::composites::issues::refine_dialog::{RefineCheck, RefineDialog, Sending};
use crate::composites::issues::stages_card::{StagesCard, StagesView};
use crate::composites::manage::ManagePage;
use crate::composites::milestones::filter_bar::{FilterBar, FilterFacts};
use crate::composites::milestones::milestone_page::MilestoneFacts;
use crate::composites::milestones::milestone_panel::MilestonePanel;
use crate::composites::milestones::milestone_panel::progress;
use crate::composites::navigation::group_list::{GroupList, GroupListGroup};
use crate::composites::navigation::page_header::{PageFact, PageHeader, labelled};
use crate::composites::navigation::side_nav::{
    self, SideNav, SideNavAgent, SideNavArea, SideNavPlace, SideNavProject, move_area, move_project,
};
use crate::composites::projects::add_project_dialog::{
    self, AddDraft, AddEvent, AddProjectDialog, AddScreen, AddSending,
};
use crate::composites::projects::project_card::ProjectCardFacts;
use crate::composites::projects::project_work::{ProjectWork, ProjectWorkFacts};
use crate::daemon::{Action as ConnectionAction, Watch};
use crate::list_state::{self, rows_in_reach};
use crate::pages::part::{Build, Counts, Part, Slot};
use crate::runs;
use crate::stages::CardIssue;

mod agent;
mod all;
use all::{AgentSideFacts, AllHeaderFacts};
pub use all::{AllView, Screen};
mod card;
mod create;
use create::Creation;
mod daemons;
use daemons::DaemonsUi;
pub use daemons::OnDaemons;
mod editor;
mod list;
mod needs;
mod problems;
pub use problems::OpenIssues;
use problems::{DetailsFacts, Opened, ProblemFacts, ProblemListFacts, Reports, count_view};
mod room;
use room::{Room, RoomFacts, room_actions};
mod run;
pub use card::Reader;
use card::{CardState, PaneCard};
pub use list::ListCard;
use list::{ListState, Reach};
use run::RunUi;
pub use run::{PreviewFacts, RunFacts};

/// An issue row dragged in the milestone list.
#[derive(Clone)]
pub struct DraggedIssue(pub SharedString);

/// A milestone's card dragged in the milestone list.
#[derive(Clone)]
pub struct DraggedMilestone(pub SharedString);

/// What the Project page shows, in the shape of its parts' props.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectView {
    pub tracker_id: Option<String>,
    pub tracker_name: Option<String>,
    pub open_milestones: Vec<String>,
    pub writes: Vec<temet_work_view::view::WriteLine>,
    /// The areas and their projects.
    pub areas: Vec<SideNavArea>,
    /// The projects in no area, at the top level.
    pub projects: Vec<SideNavProject>,
    /// The id of the project on screen.
    pub project: SharedString,
    /// How many of the project's issues are at each stage, every stage in the daemon's order.
    /// The page draws no StageCounts now; the board's lanes say their own.
    pub stages: Vec<(Stage, usize)>,
    /// The columns from the project flow, in order.
    pub columns: Option<Vec<BoardColumn>>,
    /// The page title: the project's name.
    pub title: SharedString,
    /// Where the project's issues and code live.
    pub facts: Vec<PageFact>,
    /// What the daemon reports wrong now, on every project.
    pub problems: Vec<Problem>,
    /// The milestones with open issues, for the list.
    pub milestones: Vec<Milestone>,
    /// The same issues as the board's lanes.
    pub lanes: Vec<BoardLane>,
    /// The groups that work on the project and their live agents, for the Agents view.
    pub groups: Vec<GroupListGroup>,
    /// What each issue's pane shows beyond its row, by key.
    pub details: HashMap<SharedString, IssueDetail>,
    /// What the status row says of the daemon.
    pub daemon: DaemonView,
    /// Where the project's issues are on its tracker, such as `https://github.com/o/r/issues`.
    pub issues_url: Option<SharedString>,
    /// What the machine file lists, for Manage.
    pub machine: MachineView,
    /// What the pages across every project show.
    pub all: AllView,
}

/// What the status row says of the daemon: whether it answers, whether a person holds it, since
/// when and for how long, and how many agents run and how many of them work.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DaemonView {
    pub status: StatusData,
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
    /// The issues an agent works on, the most urgent first.
    pub work: Vec<WorkFacts>,
    /// How a person ran it: its state, since when and the times set.
    pub run: MilestoneRun,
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

/// What an issue's pane shows beyond its row: its review round, facts and available cards.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IssueDetail {
    pub version: u64,
    pub editor: Option<temet_work_view::workflow::EditableWorkflow>,
    pub updated_ms: Option<u64>,
    pub notes: Vec<temet_work_view::view::NoteLine>,
    pub messages: Vec<temet_work_view::view::MessageLine>,
    pub used: Vec<temet_work_view::used::RoleUse>,
    pub labels_repo: Option<String>,
    pub tracker_url: Option<String>,
    pub agents: Vec<temet_work_view::view::Agent>,
    pub choices: Vec<temet_work_view::role_choice::RoleChoice>,
    pub offers: Vec<temet_work_view::role_choice::Offer>,
    /// The issue as the daemon's commands name it; none when there is no daemon to send to.
    pub id: Option<IssueId>,
    /// The stages a person may move it to, as the daemon lists them; Move to offers these.
    pub moves: Vec<SharedString>,
    pub board_moves: Vec<(SharedString, SharedString)>,
    /// The agents a person may assign to it now, each with the issue it is on now.
    pub assignable: Vec<IssueActionsAgent>,
    /// The agents on it now, which a person may unassign or stop.
    pub assigned: Vec<IssueActionsAgent>,
    /// The agent a person stopped on it, while nothing starts on it until a person starts it
    /// again: Start again is in its menu.
    pub stopped: Option<SharedString>,
    /// The stage a person may start, when no agent is on it, and why that stage can't start now.
    pub start: Option<(SharedString, Option<SharedString>)>,
    /// The review round it is in; 0 before its first review.
    pub round: usize,
    pub facts: Vec<IssueFact>,
    pub plan: Option<IssuePlan>,
    pub pull: Option<IssuePullRequest>,
    /// What the view holds of it for its Stages card: its reviews, notes, waits and agents.
    pub card: CardIssue,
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

/// The `refine` command a Save sends for `issue`: the title when it differs from the one the
/// dialog opened with, and the checks when they differ, or `None` with nothing changed. With
/// `send` a command always goes.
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

/// Takes the text a person copies.
pub type Clipboard = Rc<dyn Fn(&str, &mut App)>;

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
    title: Option<SharedString>,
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

/// The page's notices by the start of their ids: the connection's, the one about another build
/// and the one that there are no projects.
const NOTICES: [&str; 3] = ["notice", "newer", "projects"];

/// The Project page: a window's view, holding what it shows and what the person has chosen.
pub struct Project {
    creation: Creation,
    view: ProjectView,
    /// Whether there is no view to draw: the page then draws its notice and nothing else.
    blank: bool,
    /// Whether the page has had a view: the first one opens its first issue.
    opened: bool,
    notice: Option<Notice>,
    /// The notice that a newer build of the app is installed.
    newer_build: Option<Notice>,
    /// The details of that notice when the person dismissed it, which name the build.
    newer_dismissed: Option<Vec<(SharedString, SharedString)>>,
    /// Why there is no board though nothing failed to answer, for the status row.
    no_board: Option<SharedString>,
    /// The notice that the daemon has no projects.
    no_projects: Option<Notice>,
    /// How the notice's buttons act; none on sample data.
    on_notice: Option<OnAction>,
    /// Which of the [`NOTICES`] show their details.
    details_open: [bool; NOTICES.len()],
    /// Whether the list of problems is on show.
    problems_open: bool,
    /// Whether that list shows the cleared ones too.
    cleared_open: bool,
    reports: Reports,
    opened_problem: Opened,
    /// The text copied last, from a notice or a problem's details.
    copied: Option<SharedString>,
    /// Takes what a person copies; the system's clipboard for none.
    clipboard: Option<Clipboard>,
    /// The issue open in the pane; none with the pane closed.
    selected: Option<SharedString>,
    mode: ViewMode,
    grouping: Grouping,
    pub pane_reads: crate::pane_reads::PaneReads,
    pane_generation: u64,
    /// The toast on show.
    toast: Option<Toasted>,
    /// Whether the selected issue's actions menu is open.
    actions_open: bool,
    /// How a command reaches the daemon; none on sample data.
    sender: Option<Sender>,
    /// How the Stages card reads from the daemon; none on sample data.
    reader: Option<Reader>,
    /// Each issue's Stages card, by key, kept while the window runs.
    cards: HashMap<SharedString, CardState>,
    /// The issue whose card reads now: the one open in the pane.
    card_for: Option<SharedString>,
    /// The card's read armed for the end of its second.
    card_timer: Option<Task<()>>,
    agent_pane: Option<crate::composites::issues::agent_pane::AgentPane>,
    screen_timer: Option<Task<()>>,
    screen_generation: u64,
    window_active: bool,
    activation: Option<gpui::Subscription>,
    /// The focus of the selected issue's actions button.
    actions_focus: Option<FocusHandle>,
    /// The RefineDialog, while it is open.
    refining: Option<Refining>,
    /// AddProjectDialog's screen, answers and what it sent, while it is open.
    adding: Option<AddDraft>,
    /// Manage, while it is on show in place of the project: the project it was opened for.
    manage: Option<ManageOpen>,
    /// The project whose SideNav menu is open at first.
    nav_menu: Option<SharedString>,
    /// The issue the pane held before the one it holds now, which closes while the new one opens.
    previous: Option<SharedString>,
    /// When the pane started closing `previous`.
    left_at: Option<Instant>,
    /// The issue the pane drew last.
    drawn: Option<SharedString>,
    /// Which page the main column shows.
    screen: Screen,
    /// The project the person chose in SideNav; none until they choose, when the page shows the
    /// first.
    chosen: Option<SharedString>,
    /// Maps the daemon's last view for another project.
    source: Option<Source>,
    /// The left column's width as the person dragged it.
    nav_width: Option<Pixels>,
    /// Whether the left column is folded to the rail.
    nav_collapsed: bool,
    /// The projects whose pause or start is on its way.
    work_asked: HashSet<SharedString>,
    /// The person's stops of agents, by agent id, while on their way or after they failed.
    stops: HashMap<SharedString, StopState>,
    /// The agents whose stop this run of the daemon took, also while its board does not say so.
    stopped: HashSet<SharedString>,
    asked: needs::Asked,
    /// The person's last hold or resume.
    hold: HoldState,
    watch: Option<Entity<Watch>>,
    machines_open: bool,
    /// The projects and areas the person dragged to another place in SideNav, in order. The
    /// window holds them, for as long as it runs; the daemon does not know of them.
    nav_moves: Vec<NavMove>,
    /// Whether a part's facts may differ from what the page holds: the next draw takes them.
    dirty: bool,
    /// The page's parts, each made when the page first needs it.
    parts: Parts,
    /// What the page drew itself, apart from its parts, when it last drew.
    drawn_page: Option<PageFacts>,
    /// Tells the daemon which project and issue the window follows; none on sample data.
    follow: Option<Follow>,
    /// The project and issue the window follows now.
    following: Following,
    /// The project and issue `follow` was last told of.
    told: Following,
    /// What the milestone list keeps, reads and has asked for.
    list: ListState,
    /// What the page holds of how milestones are run: the state it shows before the daemon's
    /// view does, the menu, the milestone in the right column and the times being typed.
    run: RunUi,
    room: Room,
    /// The daemon the page follows, its run and the dialog that lists the others.
    daemons: DaemonsUi,
}

/// Tells the daemon to follow a project or an issue (true), or to stop (false).
pub type Follow = Rc<dyn Fn(Followed, bool, &mut App)>;

/// The project and the issue the window follows.
#[derive(Clone, Debug, Default, PartialEq)]
struct Following {
    project: Option<ProjectId>,
    issue: Option<IssueId>,
}

/// Manage on show, and the project it was opened for.
#[derive(Clone, Debug, Default, PartialEq)]
struct ManageOpen {
    focus: Option<SharedString>,
    /// The row, such as `group-night-watch`, whose Remove shows without the pointer on it.
    revealed: Option<SharedString>,
}

/// A project or an area the person dragged to another place in SideNav.
#[derive(Clone, Debug)]
enum NavMove {
    Project(SharedString, SideNavPlace),
    Area(SharedString, Option<SharedString>),
}

impl Project {
    /// A page showing `view`, with the issue `selected` open in the pane.
    pub fn new(mut view: ProjectView, selected: Option<SharedString>) -> Self {
        let mut reports = Reports::default();
        reports.hear(&mut view.problems);
        let mut page = Self {
            view,
            creation: Creation::default(),
            blank: false,
            opened: true,
            notice: None,
            newer_build: None,
            newer_dismissed: None,
            no_board: None,
            no_projects: None,
            on_notice: None,
            details_open: Default::default(),
            problems_open: false,
            cleared_open: false,
            reports,
            opened_problem: Opened::default(),
            copied: None,
            clipboard: None,
            selected: None,
            mode: ViewMode::List,
            grouping: Grouping::Milestone,
            pane_reads: Default::default(),
            pane_generation: 0,
            toast: None,
            actions_open: false,
            sender: None,
            reader: None,
            cards: HashMap::new(),
            card_for: None,
            card_timer: None,
            agent_pane: None,
            screen_timer: None,
            screen_generation: 0,
            window_active: true,
            activation: None,
            actions_focus: None,
            refining: None,
            adding: None,
            manage: None,
            nav_menu: None,
            previous: None,
            left_at: None,
            drawn: None,
            screen: Screen::default(),
            chosen: None,
            source: None,
            nav_width: None,
            nav_collapsed: false,
            work_asked: HashSet::new(),
            stops: HashMap::new(),
            stopped: HashSet::new(),
            asked: Default::default(),
            hold: HoldState::default(),
            watch: None,
            machines_open: false,
            nav_moves: Vec::new(),
            dirty: true,
            parts: Parts::default(),
            drawn_page: None,
            follow: None,
            following: Following::default(),
            told: Following::default(),
            list: ListState::default(),
            run: RunUi::default(),
            room: Room::default(),
            daemons: DaemonsUi::default(),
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

    pub fn set_watch(&mut self, watch: Entity<Watch>) {
        if self.watch.as_ref() != Some(&watch) {
            self.watch = Some(watch);
            self.parts.lights = None;
            self.dirty = true;
        }
    }

    pub fn set_machines_open(&mut self, open: bool) {
        self.machines_open = open;
        self.dirty = true;
    }

    pub fn lights_renders(&self, cx: &App) -> usize {
        self.parts
            .lights
            .as_ref()
            .map_or(0, |lights| lights.read(cx).renders)
    }

    /// Replaces what the page shows with `view`, or with nothing for `None`. What the person
    /// chose stays: the issue open in the pane or the pane closed, View and Group by.
    /// The first view the page gets opens its first issue.
    pub fn set_view(&mut self, mut view: Option<ProjectView>) {
        self.dirty = true;
        self.blank = view.is_none();
        self.no_projects = None;
        if let Some(view) = &mut view {
            self.reports.hear(&mut view.problems);
        }
        let project = std::mem::replace(&mut self.view, view.unwrap_or_default()).project;
        let moved = self.on_project() && project != self.view.project;
        self.problems_open = self.problems_open && !moved;
        self.settle_problems();
        self.creation.reconcile(&self.view);
        self.asked.reconcile(&self.view);
        if let Some(pane) = &mut self.agent_pane {
            let agents = if self.screen == Screen::Agents {
                Some(&self.view.all.agents)
            } else {
                self.selected
                    .as_ref()
                    .and_then(|key| self.view.details.get(key))
                    .map(|detail| &detail.agents)
            };
            let agent = agents.and_then(|all| all.iter().find(|a| a.id == pane.agent.id));
            if let Some(agent) = agent {
                pane.agent = agent.clone();
                if agent.state == temet_work_view::view::StateWord::Ended {
                    self.screen_timer = None;
                }
            } else {
                self.back_to_issue();
            }
        }
        self.settle_runs();
        if !self.blank && !self.opened {
            self.opened = true;
            let first = self
                .on_project()
                .then_some(&self.view.milestones)
                .into_iter()
                .flatten()
                .flat_map(|m| m.issues.iter())
                .map(|i| i.key.clone())
                .next();
            if let Some(key) = first {
                self.select(&key);
            }
        }
        self.settle_awaited();
    }

    /// The project the person chose in SideNav, if they have chosen one.
    pub fn chosen(&self) -> Option<&SharedString> {
        self.chosen.as_ref()
    }

    /// How the page maps the daemon's last view for another project, or nothing on sample data.
    pub fn set_source(&mut self, source: Option<Source>) {
        self.source = source;
    }

    /// Shows the project `id`, as a click on it in SideNav does: the pane closes, a page across
    /// every project makes way for it, and the page maps the daemon's last view for it. Returns whether anything changed.
    pub fn choose_project(&mut self, id: &SharedString) -> bool {
        self.stop_awaiting();
        let back = !self.on_project();
        self.screen = Screen::Project;
        if back {
            self.back_to_issue();
        }
        if back || &self.view.project != id {
            self.set_problems_open(false);
        }
        self.following.project = Some(ProjectId::new(id.to_string()));
        if self.chosen.as_ref() == Some(id) && &self.view.project == id {
            return back;
        }
        self.chosen = Some(id.clone());
        if &self.view.project != id {
            self.close();
            self.actions_open = false;
            self.dirty = true;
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
        let moved =
            (!self.on_project() || project != self.view.project) && self.choose_project(&project);
        self.select(&issue) || moved
    }

    /// The left column's width as the person dragged it.
    pub fn nav_width(&self) -> Option<Pixels> {
        self.nav_width
    }

    pub fn set_nav_width(&mut self, width: Pixels) {
        self.nav_width = Some(width);
        self.dirty = true;
    }

    /// Whether the left column is folded to the rail.
    pub fn nav_collapsed(&self) -> bool {
        self.nav_collapsed
    }

    pub fn set_nav_collapsed(&mut self, collapsed: bool) {
        self.nav_collapsed = collapsed;
        self.dirty = true;
    }

    /// The person's stop of agent `id`: on its way, or why it failed.
    pub fn stop_state(&self, id: &str) -> Option<&StopState> {
        self.stops.get(id)
    }

    /// The person's last hold or resume.
    pub fn hold_state(&self) -> &HoldState {
        &self.hold
    }

    /// Whether the project `id` works by itself, and whether a change of it is on its way.
    pub fn work_facts(&self, id: &SharedString) -> Option<ProjectWorkFacts> {
        let card = self.view.all.cards.iter().find(|card| card.id == *id)?;
        Some(ProjectWorkFacts {
            pending: self.work_asked.contains(id),
            ..card.work.clone()
        })
    }

    /// Pauses the automatic work of the project `id`, or starts it when it is paused. Nothing is
    /// sent while an answer is awaited. A refusal shows in a danger toast.
    pub fn change_work(&mut self, id: &SharedString, cx: &mut Context<Self>) {
        let Some(work) = self.work_facts(id).filter(|work| !work.pending) else {
            return;
        };
        let project = temet_work_view::ids::ProjectId::new(id.to_string());
        let command = if work.paused.is_some() {
            Command::StartProject { project }
        } else {
            Command::PauseProject { project }
        };
        let Some(sender) = self.sender.clone() else {
            self.sent(Err(SAMPLE_DATA.into()));
            self.changed(cx);
            return;
        };
        self.work_asked.insert(id.clone());
        let (to, id) = (self.sent_to(&command), id.clone());
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                page.work_asked.remove(&id);
                if let Err(why) = page.late(&to, &answer).map_or(answer, Err) {
                    page.sent(Err(why));
                }
                page.changed(cx);
            })
            .ok();
        })
        .detach();
        self.changed(cx);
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
        self.dirty = true;
        let asked = match command {
            HoldCommand::Hold => Command::Hold,
            HoldCommand::Resume => Command::Resume,
        };
        let to = self.sent_to(&asked);
        let task = sender(asked, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                page.hold_answered(command, answer);
                page.apply(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to a hold or resume.
    pub fn hold_answered(&mut self, command: HoldCommand, answer: Result<String, String>) {
        self.dirty = true;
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
        self.dirty = true;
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
        self.dirty = true;
        let command = Command::Stop {
            agent: AgentId::new(id.to_string()),
        };
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        let id = id.clone();
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
                page.stop_answered(&id, answer);
                page.apply(cx);
            })
            .ok();
        })
        .detach();
    }

    /// The daemon's answer to the stop of agent `id`.
    pub fn stop_answered(&mut self, id: &SharedString, answer: Result<String, String>) {
        self.dirty = true;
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
                self.stopped.insert(id.clone());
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
        self.dirty = true;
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
        self.dirty = true;
        self.nav_moves
            .push(NavMove::Project(id.clone(), to.clone()));
    }

    /// Moves an area's card in SideNav before another (last when none), for as long as the
    /// window runs.
    pub fn move_nav_area(&mut self, id: &SharedString, before: Option<&SharedString>) {
        self.dirty = true;
        self.nav_moves
            .push(NavMove::Area(id.clone(), before.cloned()));
    }

    /// Sets the notice above the page, or clears it.
    pub fn set_notice(&mut self, notice: Option<Notice>) {
        self.notice = notice;
    }

    /// Says why there is no board though nothing failed to answer, for the status row.
    pub fn set_no_board(&mut self, why: Option<SharedString>) {
        self.dirty |= self.no_board != why;
        self.no_board = why;
    }

    /// Shows that the daemon has no projects: `daemon` for the status row and `notice` on the
    /// page. Call it after [`Project::set_view`], which clears the status row.
    pub fn set_no_projects(&mut self, daemon: DaemonView, notice: Option<Notice>) {
        self.dirty = true;
        self.view.daemon = daemon;
        self.no_projects = notice;
    }

    /// The notice that the daemon has no projects, when it is on show.
    pub fn no_projects(&self) -> Option<&Notice> {
        self.no_projects.as_ref()
    }

    /// Hands what a person presses on a notice to `act`.
    pub fn set_on_notice(&mut self, act: impl Fn(ConnectionAction, &mut App) + 'static) {
        self.on_notice = Some(Rc::new(act));
    }

    /// Shows or hides the facts under the connection notice.
    pub fn set_details_open(&mut self, open: bool) {
        self.details_open[0] = open;
    }

    /// Whether the person typed something here that is not sent: a form or a dialog that is
    /// open, or a stage's field.
    pub fn unsent(&self) -> bool {
        self.adding.is_some()
            || self.refining.is_some()
            || self.creation.unsent()
            || self.run.typing()
            || self.asked.unsent()
            || self.cards.values().any(|card| card.edits.unsent())
    }

    /// Does what a person pressed on a notice: a copy here, the rest through `on_notice`.
    fn notice_action(&mut self, action: ConnectionAction, cx: &mut Context<Self>) {
        if action == ConnectionAction::AddProject {
            self.open_add();
            cx.notify();
            return;
        }
        if let ConnectionAction::Copy(text) = &action {
            self.copy(text.clone().into(), cx);
            cx.notify();
        }
        if let Some(act) = self.on_notice.clone() {
            cx.defer(move |cx| act(action, cx));
        }
    }

    /// Copies `text`, whose button then says so. The system's clipboard is left alone while the
    /// app runs sandboxed (`TEMET_WORK_SANDBOX`).
    fn copy(&mut self, text: SharedString, cx: &mut App) {
        if let Some(clipboard) = &self.clipboard {
            clipboard(&text, cx);
        } else if std::env::var_os("TEMET_WORK_SANDBOX").is_none_or(|v| v.is_empty()) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.to_string()));
        }
        self.copied = Some(text);
    }

    /// Hands what a person copies to `take` in place of the system's clipboard.
    pub fn set_clipboard(&mut self, take: impl Fn(&str, &mut App) + 'static) {
        self.clipboard = Some(Rc::new(take));
    }

    /// The notice at `slot` of [`NOTICES`] as the page draws it.
    fn notice_view(&self, slot: usize, notice: &Notice, page: &WeakEntity<Self>) -> AnyElement {
        let (acts, details) = (page.clone(), page.clone());
        let mut shown = ConnectionNotice::new(NOTICES[slot], notice.clone());
        if NOTICES[slot] == "newer" {
            let page = page.clone();
            shown = shown.on_close(move |cx| {
                page.update(cx, |p, cx| {
                    p.newer_dismissed = p.newer_build.as_ref().map(|n| n.details.clone());
                    p.changed(cx);
                })
                .ok();
            });
        }
        shown
            .open(self.details_open[slot])
            .copied(self.copied.clone())
            .on_action(self.on_notice.is_some().then(|| -> OnAction {
                Rc::new(move |action, cx| {
                    acts.update(cx, |p, cx| p.notice_action(action, cx)).ok();
                })
            }))
            .on_details(move |cx| {
                details
                    .update(cx, |p, cx| {
                        p.details_open[slot] = !p.details_open[slot];
                        cx.notify();
                    })
                    .ok();
            })
            .into_any_element()
    }

    /// Sets the notice that a newer build of the app is installed, or clears it.
    pub fn set_newer_build(&mut self, notice: Option<Notice>) {
        self.newer_build = notice;
    }

    /// The notice that a newer build of the app is installed, when there is one the person did
    /// not dismiss.
    pub fn newer_build(&self) -> Option<&Notice> {
        let dismissed = self.newer_dismissed.as_ref();
        self.newer_build
            .as_ref()
            .filter(|notice| dismissed != Some(&notice.details))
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
        self.stop_awaiting();
        self.creation.close();
        if self.selected.as_ref() == Some(key) {
            return false;
        }
        self.back_to_issue();
        self.selected = Some(key.clone());
        self.pane_reads = Default::default();
        self.pane_generation += 1;
        self.run.page = None;
        self.following.issue = self.view.details.get(key).and_then(|d| d.id.clone());
        self.dirty = true;
        true
    }

    /// Closes the pane.
    pub fn close(&mut self) {
        self.stop_awaiting();
        self.creation.close();
        self.back_to_issue();
        self.selected = None;
        self.pane_reads = Default::default();
        self.pane_generation += 1;
        self.run.page = None;
        self.forget_closed();
        self.previous = None;
        self.left_at = None;
        self.following.issue = None;
        self.dirty = true;
    }

    /// Notes which issue the pane closes as another opens, once a frame. The one it drew last
    /// closes; a pick made while it is still closing leaves it closing, and an issue picked in
    /// between, which never showed, does not close at all, as `Change` plays it.
    fn note_pane_change(&mut self, cx: &App) {
        let key = self.shown().map(|i| i.key.clone());
        let drawn = self.drawn.clone();
        if key != drawn {
            let at = motion::now(cx);
            let closing = self.previous.is_some()
                && self
                    .left_at
                    .is_some_and(|t| at.saturating_duration_since(t) < Change::closing(cx));
            if key.is_none() {
                self.previous = None;
                self.left_at = None;
            } else if !closing {
                self.previous = self.drawn.take();
                self.left_at = self.previous.as_ref().map(|_| at);
            }
        }
        self.drawn = key;
    }

    /// The key of the issue open in the pane.
    pub fn selected(&self) -> Option<&SharedString> {
        self.selected.as_ref()
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
        self.dirty = true;
    }

    pub fn grouping(&self) -> Grouping {
        self.grouping
    }

    pub fn set_grouping(&mut self, grouping: Grouping) {
        self.grouping = grouping;
        self.dirty = true;
    }

    /// Sends the page's commands to the daemon with `sender`.
    pub fn set_sender(
        &mut self,
        sender: impl Fn(Command, &mut App) -> Task<Result<String, String>> + 'static,
    ) {
        self.sender = Some(Rc::new(sender));
    }

    /// Tells the daemon with `follow` which project and issue the window follows: an issue while
    /// its pane is open, and the project on screen once [`Project::follow_shown`] or a choice of
    /// one names it. Each change is told once, after the work of the person's action.
    pub fn set_follow(&mut self, follow: impl Fn(Followed, bool, &mut App) + 'static) {
        self.follow = Some(Rc::new(follow));
    }

    /// Follows the project the page shows, unless the window follows one already, the page has no
    /// view or it shows every project.
    pub fn follow_shown(&mut self, cx: &mut App) {
        if self.following.project.is_none() && !self.blank && self.on_project() {
            self.following.project = Some(ProjectId::new(self.view.project.to_string()));
        }
        self.tell_follow(cx);
    }

    /// Tells `follow` what the window follows now, nothing while it shows every project, when it
    /// differs from what it was told last: the issue it stops following first, then the project, then the issue it follows.
    fn tell_follow(&mut self, cx: &mut App) {
        let Some(follow) = self.follow.clone() else {
            return;
        };
        let now = if self.on_project() {
            self.following.clone()
        } else {
            Following::default()
        };
        if self.told == now {
            return;
        }
        let was = std::mem::replace(&mut self.told, now.clone());
        let mut calls = Vec::new();
        let issue_changed = was.issue != now.issue;
        if issue_changed && let Some(issue) = was.issue {
            calls.push((Followed::Issue(issue), false));
        }
        if was.project != now.project {
            calls.extend(was.project.map(|p| (Followed::Project(p), false)));
            calls.extend(now.project.map(|p| (Followed::Project(p), true)));
        }
        if issue_changed && let Some(issue) = now.issue {
            calls.push((Followed::Issue(issue), true));
        }
        cx.defer(move |cx| {
            for (followed, on) in calls {
                follow(followed, on, cx);
            }
        });
    }

    /// Whether the selected issue's actions menu is open.
    pub fn actions_open(&self) -> bool {
        self.actions_open
    }

    /// Opens or closes the selected issue's actions menu.
    pub fn set_actions_open(&mut self, open: bool) {
        self.actions_open = open;
        self.dirty = true;
    }

    /// The command that moves the selected issue to `stage`, when the daemon gave its id.
    pub fn move_command(&self, stage: Stage) -> Option<Command> {
        self.move_command_for(self.selected.as_ref()?, stage)
    }

    /// The command that moves the issue `key` to `stage`, when the daemon gave its id.
    pub fn move_command_for(&self, key: &SharedString, stage: Stage) -> Option<Command> {
        self.named_move_command(key, word(stage).name())
    }

    fn named_move_command(&self, key: &SharedString, stage: &str) -> Option<Command> {
        let detail = self.view.details.get(key)?;
        let issue = detail.id.clone()?;
        Some(Command::Move {
            guard: temet_work_view::version::Guard {
                expect: Some(temet_work_view::version::Version::Revision(detail.version)),
                force: false,
            },
            issue,
            stage: stage.into(),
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
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                let answer = page.late(&to, &answer).map_or(answer, Err);
                page.sent(answer.map_err(prefix));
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
            self.move_issue(&key, word(stage).name(), cx);
        }
    }

    /// Moves the issue `key` to `stage`, from its card's drag or menu or the pane's menu, as
    /// [`Project::move_to`] does for the selected issue.
    pub fn move_issue(&mut self, key: &SharedString, stage: &str, cx: &mut Context<Self>) {
        self.actions_open = false;
        self.dirty = true;
        if let Some(command) = self.named_move_command(key, stage) {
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
        self.dirty = true;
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
                title: None,
                message: text.into(),
                intent: Intent::None,
            },
            Err(why) => Toasted {
                title: None,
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
        self.dirty = true;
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

    /// Save, or "Save and send to refiner" with `send`: sends what changed as a person's `refine`
    /// and keeps the buttons busy until the answer. Done closes the dialog; a refusal or a failure
    /// shows its reason in the dialog, which keeps the edit.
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
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        cx.spawn_in(window, async move |page, cx| {
            let answer = task.await;
            page.update_in(cx, |page, window, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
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

    /// Shows Manage in place of the project, for the project `focus` when given: the issue pane
    /// closes.
    pub fn open_manage(&mut self, focus: Option<SharedString>) {
        self.close();
        self.actions_open = false;
        self.dirty = true;
        self.manage = Some(ManageOpen {
            focus,
            revealed: None,
        });
    }

    /// Takes Manage away, showing the project again. Returns whether it was on show.
    pub fn close_manage(&mut self) -> bool {
        self.dirty = true;
        self.manage.take().is_some()
    }

    /// Shows the Remove of the Manage row `row`, such as `agent-quick`, as if the pointer were
    /// on it: for screenshots.
    pub fn reveal_manage_remove(&mut self, row: &str) {
        if let Some(open) = &mut self.manage {
            open.revealed = Some(row.to_string().into());
        }
    }

    /// Opens the menu of the project `id` in SideNav: for screenshots.
    pub fn open_project_menu(&mut self, id: &str) {
        self.nav_menu = Some(id.to_string().into());
        self.dirty = true;
    }

    /// Whether Manage is on show.
    pub fn managing(&self) -> bool {
        self.manage.is_some()
    }

    /// The project Manage was opened for, while it is on show.
    pub fn manage_focus(&self) -> Option<&SharedString> {
        self.manage.as_ref()?.focus.as_ref()
    }

    /// Sends one change to the machine's projects, groups or agents. The daemon's answer shows
    /// in the toast, a refusal with the danger intent.
    pub fn change_machine(&mut self, change: MachineChange, cx: &mut Context<Self>) {
        self.dirty = true;
        self.send(Command::Machine { change }, None, cx);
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

    /// Acts on a press or an edit in AddProjectDialog: Read sends `read_repo`, Next sends
    /// `add_project` with `print` once every needed answer reads, and Add sends `add_project`.
    /// Nothing is sent while an answer is awaited.
    pub fn add_event(&mut self, event: &AddEvent, cx: &mut Context<Self>) {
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
                let before = d.answers.insert(*flag, text.clone());
                if *flag == "runtime" && before.is_some_and(|b| b.trim() != text.trim()) {
                    d.answers.remove("model");
                    d.answers.remove("effort");
                }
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
                d.done = None;
                (!source.is_empty())
                    .then_some((AddSending::Read, Command::ReadRepo { source, path: None }))
            }
            AddEvent::Choose => {
                self.choose_folder(cx);
                return;
            }
            AddEvent::Enroll => add_project_dialog::enrolls(d).map(|answers| {
                (
                    AddSending::Add,
                    Command::AddProject {
                        answers,
                        print: false,
                    },
                )
            }),
            AddEvent::Change => {
                if let Some(defaults) = d.says().and_then(|says| says.defaults.clone()) {
                    d.answers = add_project_dialog::filled(&defaults);
                    d.screen = AddScreen::Questions;
                    d.not_done = None;
                }
                None
            }
            AddEvent::Open(id) => {
                if self.view.all.cards.iter().any(|card| card.id == *id) {
                    self.adding = None;
                    self.choose_project(id);
                } else {
                    d.not_done =
                        Some("temet-work is still reading it. Try again in a moment.".into());
                }
                None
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
                let asked = add_project_dialog::asked(&says, &d.answers);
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
                let asked = add_project_dialog::asked(&says, &d.answers);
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

    /// Asks for a folder with the system's picker, and reads the one chosen.
    fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn(async move |page, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else {
                return;
            };
            if let Some(folder) = paths.into_iter().next() {
                page.update(cx, |page, cx| page.enroll_folder(&folder, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// Opens AddProjectDialog on `folder`, chosen or dropped, and reads it. Nothing happens while
    /// the dialog waits for an answer.
    pub fn enroll_folder(&mut self, folder: &std::path::Path, cx: &mut Context<Self>) {
        if self.adding.as_ref().is_some_and(|d| d.sending.is_some()) {
            return;
        }
        self.adding = Some(AddDraft {
            source: folder.display().to_string().into(),
            ..AddDraft::default()
        });
        self.add_event(&AddEvent::Read, cx);
        self.changed(cx);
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
        let to = self.sent_to(&command);
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.drop_late(&to, &answer, cx) {
                    return;
                }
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
                match serde_json::from_str::<temet_work_view::files::RepoSays>(&text) {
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
    fn shown(&self) -> Option<Cow<'_, IssueSummary>> {
        self.summary(self.selected.as_ref()?)
    }

    /// The issue `key`'s row, when the view or the repository's closed issues list it.
    fn summary(&self, key: &SharedString) -> Option<Cow<'_, IssueSummary>> {
        self.view
            .milestones
            .iter()
            .flat_map(|m| m.issues.iter())
            .find(|i| &i.key == key)
            .map(Cow::Borrowed)
            .or_else(|| self.closed_issue(key).map(Cow::Owned))
    }

    /// What the pane shows of the issue `key` beyond its row; a closed one has its id and address.
    fn detail_of(&self, key: &SharedString) -> Option<Cow<'_, IssueDetail>> {
        if let Some(detail) = self.view.details.get(key) {
            return Some(Cow::Borrowed(detail));
        }
        self.closed_issue(key)?;
        Some(Cow::Owned(IssueDetail {
            id: IssueId::parse(key),
            tracker_url: list_state::number_of(key)
                .zip(self.view.issues_url.as_ref())
                .map(|(number, base)| format!("{}/{number}", base.trim_end_matches('/'))),
            ..IssueDetail::default()
        }))
    }
}

/// The actions menu for the issue `key` at `stage`, behind the pane's actions button and a card's,
/// each item sending its command for that issue. There is no menu without the issue's id, and a
/// card's menu closes with `dismiss` once an item has done its work.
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
                    p.changed(cx);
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
                    p.changed(cx);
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
                p.changed(cx);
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
                p.changed(cx);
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
                    p.changed(cx);
                })
                .ok();
        });
    }
    actions
}

/// SideNav's facts: the areas and projects with each agent by its id alone, whose row a part of
/// its own draws.
#[derive(Clone, PartialEq)]
struct NavFacts {
    blank: bool,
    areas: Vec<SideNavArea>,
    projects: Vec<SideNavProject>,
    selected: SharedString,
    here: bool,
    collapsed: bool,
    managing: bool,
    /// Every project or every agent is on show.
    all: bool,
    menu: Option<SharedString>,
}

/// An agent's row in SideNav: the agent, its project's colour and its piece of the bracket.
#[derive(Clone, PartialEq)]
struct AgentFacts {
    agent: SideNavAgent,
    colour: ProjectColour,
    piece: Piece,
}

/// The page head: the project's name and where it lives, and the View and Group by chosen.
#[derive(Clone, PartialEq)]
struct HeaderFacts {
    title: SharedString,
    facts: Vec<PageFact>,
    mode: ViewMode,
    grouping: Grouping,
    problems: ProblemFacts,
    room: RoomFacts,
    work: Option<ProjectWorkFacts>,
}

/// The status row: the daemon's line, whether it answers, and the person's hold or resume.
#[derive(Clone, PartialEq)]
struct StatusFacts {
    /// What the daemon is called; none on sample data.
    name: Option<SharedString>,
    lights: Entity<StatusLights>,
    machines_open: bool,
    daemon: DaemonView,
    answering: bool,
    /// Why there is no board though nothing failed to answer.
    no_board: Option<SharedString>,
    hold: HoldState,
}

/// The board: its lanes, the issue open in the pane, and how wide the pane lies over it.
#[derive(Clone, PartialEq)]
struct BoardFacts {
    columns: Option<Vec<BoardColumn>>,
    lanes: Vec<BoardLane>,
    selected: Option<SharedString>,
    pane_over: Option<Pixels>,
}

/// An issue's card on the board: the issue in its lane, whether it is open in the pane, and
/// whether it has an actions menu.
#[derive(Clone, PartialEq)]
struct CardFacts {
    issue: BoardIssue,
    lane: SharedString,
    selected: bool,
    menu: bool,
}

/// A panel of the list: its milestone's figures, or the summary of all issues, and its issues
/// by their keys, stages, groups and milestones alone, whose rows parts of their own draw.
#[derive(Clone, PartialEq)]
struct PanelFacts {
    table: SharedString,
    name: SharedString,
    due: Option<SharedString>,
    done: Option<usize>,
    total: Option<usize>,
    note: Option<SharedString>,
    summary: Option<SharedString>,
    issues: Vec<IssueSummary>,
    key_width: Pixels,
    any_agent: bool,
    by: Option<GroupBy>,
    card: Option<ListCard>,
}

/// The rows and panels the list gives its parts.
type Listed = (
    Vec<(SharedString, RowFacts)>,
    Vec<(SharedString, PanelFacts)>,
);

/// An issue's row in the list: the issue, whether it is open in the pane, and what its table
/// gives it.
#[derive(Clone, PartialEq)]
struct RowFacts {
    issue: IssueSummary,
    selected: bool,
    table: RowTable,
    /// Drawn as a row of a milestone's card, with what became of its move.
    card: bool,
    done: bool,
    /// Drawn with its squares dimmed, as a row of a paused milestone.
    paused: bool,
    moving: Option<Moving>,
}

/// An issue as its pane draws it: its row, what its pane shows and its Stages card.
#[derive(Clone, PartialEq)]
struct PaneIssue {
    summary: IssueSummary,
    detail: IssueDetail,
    card: Option<PaneCard>,
}

/// The issue open in the pane, whether its actions menu is open, the sections folded, whether
/// the pane is wide, how many were closed before it, and the issue it held before, while that
/// one closes.
#[derive(Clone, PartialEq)]
struct PaneFacts {
    agent: Option<crate::composites::issues::agent_pane::AgentPane>,
    issue: PaneIssue,
    reads: crate::pane_reads::PaneReads,
    actions_open: bool,
    /// Whether the person's start of the issue is on its way.
    starting: bool,
    folded: BTreeSet<SharedString>,
    wide: bool,
    closes: u64,
    before: Option<PaneIssue>,
}

/// What the page draws itself around its parts, which a view can change without a person.
#[derive(Clone, PartialEq)]
struct PageFacts {
    blank: bool,
    notice: Option<Notice>,
    no_projects: Option<Notice>,
    newer_build: Option<Notice>,
    problems_open: bool,
    problem_details: Option<DetailsFacts>,
    mode: ViewMode,
    grouping: Grouping,
    shown: Option<SharedString>,
    screen: Screen,
    projects: Vec<SharedString>,
    panels: Vec<SharedString>,
    creations: Vec<temet_work_view::view::WriteLine>,
    options: Option<(Vec<String>, Vec<temet_work_view::pane::Label>)>,
    manage: Option<(MachineView, Option<SharedString>)>,
    run: Option<crate::daemon::Run>,
}

/// The board's layout and where a drag takes hold, which its cards draw in.
type Wiring = Rc<RefCell<Option<(Places, Rc<Cell<Point<Pixels>>>)>>>;

/// Parts by their keys, shared with the part that places them.
type Keyed<F> = Rc<RefCell<HashMap<SharedString, Entity<Part<F>>>>>;

/// The page's parts. Those of a View not on show are dropped, and made again when it is.
#[derive(Default)]
struct Parts {
    nav: Option<Entity<Part<NavFacts>>>,
    agents: Keyed<AgentFacts>,
    header: Option<Entity<Part<HeaderFacts>>>,
    problems: Option<Entity<Part<ProblemListFacts>>>,
    status: Option<Entity<Part<StatusFacts>>>,
    lights: Option<Entity<StatusLights>>,
    pane: Option<Entity<Part<PaneFacts>>>,
    milestone: Option<Entity<Part<MilestoneFacts>>>,
    board: Option<Entity<Part<BoardFacts>>>,
    cards: Keyed<CardFacts>,
    /// The board's layout and where a drag takes hold, which its cards draw in.
    wiring: Wiring,
    panels: Vec<(SharedString, Entity<Part<PanelFacts>>)>,
    rows: Keyed<RowFacts>,
    lines: Keyed<WorkFacts>,
    filter: Option<Entity<Part<FilterFacts>>>,
    reaches: Rc<RefCell<HashMap<SharedString, Rc<Reach>>>>,
    groups: Option<Entity<Part<Vec<GroupListGroup>>>>,
    all_header: Option<Entity<Part<AllHeaderFacts>>>,
    world: Option<Entity<Part<WorldFacts>>>,
    needs: Option<Entity<Part<needs::NeedsFacts>>>,
    next: Option<Entity<Part<Vec<WorkRowFacts>>>>,
    projects: Keyed<ProjectCardFacts>,
    /// The ids of `projects`, in the order their cards are drawn.
    project_order: Vec<SharedString>,
    machines: Option<Entity<Part<Vec<GroupListGroup>>>>,
    agent_side: Option<Entity<Part<AgentSideFacts>>>,
}

/// Gives `part` its `facts`, or makes it with them when there is none: while the window draws
/// with `drawing`, else notifying it of a change.
fn keep<F: Clone + PartialEq + 'static>(
    part: &mut Option<Entity<Part<F>>>,
    facts: F,
    drawing: bool,
    slot: Slot,
    build: impl FnOnce() -> Build<F>,
    cx: &mut App,
) {
    match part {
        Some(part) => give(part, facts, drawing, cx),
        None => *part = Some(cx.new(|_| Part::new(facts, slot, build()))),
    }
}

/// Gives `part` its `facts`, as [`keep`] does.
fn give<F: Clone + PartialEq + 'static>(
    part: &Entity<Part<F>>,
    facts: F,
    drawing: bool,
    cx: &mut App,
) {
    part.update(cx, |p, cx| {
        if drawing {
            p.sync_drawing(facts);
        } else {
            p.sync(facts, cx);
        }
    });
}

/// [`keep`] for parts by key: each of `items` keeps its part or gets one, and a part whose key
/// is not among them is dropped. `change` gives an existing part its facts.
fn keep_keyed<F: Clone + PartialEq + 'static>(
    parts: &Keyed<F>,
    items: Vec<(SharedString, F)>,
    drawing: bool,
    build: impl Fn() -> Build<F>,
    change: impl Fn(&mut F, F),
    cx: &mut App,
) {
    let mut parts = parts.borrow_mut();
    let keys: HashSet<&SharedString> = items.iter().map(|(k, _)| k).collect();
    parts.retain(|k, _| keys.contains(k));
    for (key, facts) in items {
        match parts.get(&key) {
            Some(part) => part.update(cx, |p, cx| {
                let apply = |f: &mut F| change(f, facts);
                if drawing {
                    p.sync_drawing_with(apply);
                } else {
                    p.sync_with(apply, cx);
                }
            }),
            None => {
                let part = cx.new(|_| Part::new(facts, Slot::Cached, build()));
                parts.insert(key, part);
            }
        }
    }
}

/// The key of an agent's row: its project and its id.
fn agent_key(project: &SharedString, agent: &SharedString) -> SharedString {
    SharedString::from(format!("{project}/{agent}"))
}

/// The view of the part `key` of `parts`, when there is one.
fn view_of<F: Clone + PartialEq + 'static>(
    parts: &Keyed<F>,
    key: &SharedString,
    cx: &App,
) -> Option<AnyElement> {
    let part = parts.borrow().get(key).cloned()?;
    Some(Part::view(&part, cx))
}

/// An issue as the list's panel holds it: by its key, stage, group and milestone alone.
fn listed(issue: &IssueSummary) -> IssueSummary {
    IssueSummary {
        key: issue.key.clone(),
        title: SharedString::default(),
        stage: issue.stage,
        squares: Vec::new(),
        failed: None,
        group: issue.group.clone(),
        milestone: issue.milestone.clone(),
        agents: Vec::new(),
        updated: SharedString::default(),
        decisions: 0,
        status: issue.status,
    }
}

impl Project {
    /// Brings the parts up to date with what the page holds, notifying each part whose facts
    /// changed, and draws the page again only when what it draws itself changed. Call it after
    /// changing the page outside a draw, in place of notifying the page.
    pub fn apply(&mut self, cx: &mut Context<Self>) {
        self.clear_moves();
        self.read_list(cx);
        self.card_reads(cx);
        self.read_pane(cx);
        self.sync_parts(false, cx);
        let page = self.page_facts();
        if self.drawn_page.as_ref() != Some(&page) {
            self.drawn_page = Some(page);
            cx.notify();
        }
        self.tell_follow(cx);
    }

    /// [`Project::apply`] for a person's action, which draws the page again as well.
    pub fn changed(&mut self, cx: &mut Context<Self>) {
        self.apply(cx);
        cx.notify();
    }

    /// How often each part of the page has been drawn and its facts changed, by its id, such as
    /// `nav`, `header`, `problems`, `agent:PROJECT/AGENT`, `card:KEY`, `panel:NAME` and `row:KEY`; across
    /// every project `world`, `card:project:ID` and `machines`.
    pub fn part_counts(&self, cx: &App) -> BTreeMap<String, Counts> {
        fn one<F: Clone + PartialEq + 'static>(
            all: &mut BTreeMap<String, Counts>,
            id: String,
            part: &Entity<Part<F>>,
            cx: &App,
        ) {
            all.insert(id, part.read(cx).counts());
        }
        let mut all = BTreeMap::new();
        let p = &self.parts;
        if let Some(part) = &p.nav {
            one(&mut all, "nav".into(), part, cx);
        }
        if let Some(part) = &p.header {
            one(&mut all, "header".into(), part, cx);
        }
        if let Some(part) = &p.problems {
            one(&mut all, "problems".into(), part, cx);
        }
        if let Some(part) = &p.status {
            one(&mut all, "status".into(), part, cx);
        }
        if let Some(part) = &p.pane {
            one(&mut all, "pane".into(), part, cx);
        }
        if let Some(part) = &p.milestone {
            one(&mut all, "milestone".into(), part, cx);
        }
        if let Some(part) = &p.board {
            one(&mut all, "board".into(), part, cx);
        }
        if let Some(part) = &p.groups {
            one(&mut all, "groups".into(), part, cx);
        }
        for (key, part) in p.agents.borrow().iter() {
            one(&mut all, format!("agent:{key}"), part, cx);
        }
        for (key, part) in p.cards.borrow().iter() {
            one(&mut all, format!("card:{key}"), part, cx);
        }
        for (name, part) in &p.panels {
            one(&mut all, format!("panel:{name}"), part, cx);
        }
        for (key, part) in p.rows.borrow().iter() {
            one(&mut all, format!("row:{key}"), part, cx);
        }
        for (key, part) in p.lines.borrow().iter() {
            one(&mut all, format!("line:{key}"), part, cx);
        }
        if let Some(part) = &p.filter {
            one(&mut all, "filter".into(), part, cx);
        }
        if let Some(part) = &p.all_header {
            one(&mut all, "header".into(), part, cx);
        }
        if let Some(part) = &p.world {
            one(&mut all, "world".into(), part, cx);
        }
        if let Some(part) = &p.needs {
            one(&mut all, "needs".into(), part, cx);
        }
        if let Some(part) = &p.next {
            one(&mut all, "next".into(), part, cx);
        }
        for (id, part) in p.projects.borrow().iter() {
            one(&mut all, format!("card:project:{id}"), part, cx);
        }
        if let Some(part) = &p.machines {
            one(&mut all, "machines".into(), part, cx);
        }
        if let Some(part) = &p.agent_side {
            one(&mut all, "pane".into(), part, cx);
        }
        all
    }

    /// What the page draws itself around its parts.
    fn page_facts(&self) -> PageFacts {
        PageFacts {
            blank: self.blank,
            notice: self.notice.clone(),
            no_projects: self.no_projects.clone(),
            newer_build: self.newer_build().cloned(),
            problems_open: self.problems_open,
            problem_details: self.details_facts(),
            mode: self.mode,
            grouping: self.grouping,
            shown: self.shown().map(|i| i.key.clone()),
            screen: self.screen.clone(),
            projects: self.parts.project_order.clone(),
            creations: self.creations().cloned().collect(),
            options: self.creation.issue_open().then(|| {
                (
                    self.view.open_milestones.clone(),
                    self.list.repo.labels.clone(),
                )
            }),
            panels: self.parts.panels.iter().map(|(n, _)| n.clone()).collect(),
            manage: self
                .manage
                .as_ref()
                .map(|m| (self.view.machine.clone(), m.focus.clone())),
            run: self.daemons.run.clone(),
        }
    }

    /// Gives every part on show its facts from what the page holds, as [`keep`] does, and
    /// makes or drops parts to match.
    fn sync_parts(&mut self, drawing: bool, cx: &mut Context<Self>) {
        self.settle_problems();
        self.dirty = false;
        let page = cx.entity().downgrade();
        let focus = self.actions_focus(cx);
        self.sync_nav(&page, drawing, cx);
        self.sync_all(&page, drawing, cx);
        self.sync_problems(&page, drawing, cx);
        let problems = self.problem_facts(cx);
        let room = self.room_facts(cx);
        let view = &self.view;
        let header = HeaderFacts {
            title: view.title.clone(),
            facts: view.facts.clone(),
            mode: self.mode,
            grouping: self.grouping,
            problems,
            room,
            work: self.work_facts(&view.project),
        };
        let lights = self.parts.lights.get_or_insert_with(|| {
            let page = page.clone();
            cx.new(|cx| {
                StatusLights::new(
                    self.watch.clone(),
                    move |project, cx| {
                        page.update(cx, |page, cx| {
                            page.send(Command::ReadTracker { project }, None, cx);
                            page.apply(cx);
                        })
                        .ok();
                    },
                    cx,
                )
            })
        });
        lights.update(cx, |lights, cx| lights.sync(&view.daemon.status, cx));
        let status = StatusFacts {
            name: self.daemons.name.clone(),
            lights: lights.clone(),
            machines_open: self.machines_open,
            daemon: view.daemon.clone(),
            answering: view.daemon.answering,
            no_board: self.no_board.clone(),
            hold: self.hold.clone(),
        };
        let pane = self.pane_facts(cx);
        if self.on_project() {
            let built = page.clone();
            keep(
                &mut self.parts.header,
                header,
                drawing,
                Slot::Cached,
                || header_build(built),
                cx,
            );
        } else {
            self.parts.header = None;
        }
        let built = page.clone();
        keep(
            &mut self.parts.status,
            status,
            drawing,
            Slot::Cached,
            || status_build(built),
            cx,
        );
        if let Some(pane) = pane {
            let built = page.clone();
            keep(
                &mut self.parts.pane,
                pane,
                drawing,
                Slot::Every,
                || pane_build(built, focus),
                cx,
            );
        }
        match self.milestone_facts(clock::epoch_ms(cx)) {
            Some(facts) => {
                let built = page.clone();
                keep(
                    &mut self.parts.milestone,
                    facts,
                    drawing,
                    Slot::Every,
                    || run::milestone_build(built),
                    cx,
                );
            }
            None => self.parts.milestone = None,
        }
        let mode = (!self.blank && self.on_project()).then_some(self.mode);
        if mode == Some(ViewMode::Board) {
            self.sync_board(&page, drawing, cx);
        } else {
            self.parts.board = None;
            self.parts.cards.borrow_mut().clear();
        }
        if mode == Some(ViewMode::List) {
            self.sync_list(&page, drawing, cx);
        } else {
            self.parts.panels.clear();
            self.parts.rows.borrow_mut().clear();
            self.parts.lines.borrow_mut().clear();
            self.parts.filter = None;
        }
        if mode == Some(ViewMode::Agents) {
            let groups = self.view.groups.clone();
            let built = page.clone();
            keep(
                &mut self.parts.groups,
                groups,
                drawing,
                Slot::Cached,
                || groups_build(built),
                cx,
            );
        } else {
            self.parts.groups = None;
        }
    }

    /// The pane's facts now, while an issue is open in it.
    fn pane_facts(&self, cx: &App) -> Option<PaneFacts> {
        let now_ms = clock::epoch_ms(cx);
        let of = |issue: Cow<'_, IssueSummary>| {
            let detail = self.detail_of(&issue.key).map(Cow::into_owned);
            PaneIssue {
                detail: self.with_overturns(&issue.key, detail.unwrap_or_default()),
                card: self.pane_card(&issue.key, now_ms),
                summary: issue.into_owned(),
            }
        };
        let issue = of(self.shown()?);
        let before = self.previous.as_ref().and_then(|key| self.summary(key));
        Some(PaneFacts {
            agent: self.agent_pane(),
            starting: self.starting(&issue.summary.key),
            issue,
            reads: self.pane_reads.clone(),
            actions_open: self.actions_open,
            folded: self.folded().clone(),
            wide: self.side_drawn(cx).0 >= gpui::px(600.),
            closes: self.closes(),
            before: before.map(of),
        })
    }

    /// SideNav and its agents' rows.
    fn sync_nav(&mut self, page: &WeakEntity<Project>, drawing: bool, cx: &mut Context<Self>) {
        let (mut areas, mut projects) = if self.blank {
            (Vec::new(), Vec::new())
        } else {
            self.nav()
        };
        let one = self.on_project() && !self.managing();
        if !self.on_project() {
            for p in areas
                .iter_mut()
                .flat_map(|a| a.projects.iter_mut())
                .chain(projects.iter_mut())
            {
                let card = self.view.all.cards.iter().find(|c| c.id == p.id);
                p.waiting = card.map_or(p.waiting, |c| c.waiting);
            }
        }
        let colours = side_nav::colours(&areas, &projects);
        let mut rows = Vec::new();
        for p in areas
            .iter_mut()
            .flat_map(|a| a.projects.iter_mut())
            .chain(projects.iter_mut())
        {
            let colour = colours
                .get(&p.id)
                .copied()
                .unwrap_or_else(|| ProjectColour::nth(0));
            for g in &mut p.groups {
                let count = g.agents.len();
                for (k, a) in g.agents.iter_mut().enumerate() {
                    let agent = std::mem::replace(a, SideNavAgent::new(a.id.clone(), Status::Idle));
                    rows.push((
                        agent_key(&p.id, &agent.id),
                        AgentFacts {
                            agent,
                            colour,
                            piece: Piece::of_agent(k, count),
                        },
                    ));
                }
            }
        }
        let nav = NavFacts {
            blank: self.blank,
            areas,
            projects,
            selected: if one {
                self.view.project.clone()
            } else {
                SharedString::default()
            },
            here: self.shown().is_none() && one,
            collapsed: self.nav_collapsed,
            managing: self.managing(),
            all: !self.on_project() && !self.managing(),
            menu: self.nav_menu.clone(),
        };
        let built = page.clone();
        let agents = self.parts.agents.clone();
        keep(
            &mut self.parts.nav,
            nav,
            drawing,
            Slot::Every,
            || nav_build(built, agents),
            cx,
        );
        let built = page.clone();
        keep_keyed(
            &self.parts.agents,
            rows,
            drawing,
            || agent_build(built.clone()),
            |f, new| *f = new,
            cx,
        );
    }

    /// The board and its cards.
    fn sync_board(&mut self, page: &WeakEntity<Project>, drawing: bool, cx: &mut Context<Self>) {
        let view = &self.view;
        let selected = self.selected.clone();
        let (side, covers) = self.side_drawn(cx);
        let board = BoardFacts {
            columns: view.columns.clone(),
            lanes: view.lanes.clone(),
            selected: selected.clone(),
            pane_over: (self.shown().is_some() && !covers).then_some(side),
        };
        let cards: Vec<(SharedString, CardFacts)> = view
            .lanes
            .iter()
            .flat_map(|lane| {
                lane.issues.iter().map(|issue| {
                    let facts = CardFacts {
                        issue: issue.clone(),
                        lane: lane.id.clone(),
                        selected: selected.as_ref() == Some(&issue.key),
                        menu: view.details.get(&issue.key).is_some_and(|d| d.id.is_some()),
                    };
                    (issue.key.clone(), facts)
                })
            })
            .collect();
        let built = page.clone();
        let (cards_shared, wiring) = (self.parts.cards.clone(), self.parts.wiring.clone());
        keep(
            &mut self.parts.board,
            board,
            drawing,
            Slot::Every,
            || board_build(built, cards_shared, wiring),
            cx,
        );
        let built = page.clone();
        let wiring = self.parts.wiring.clone();
        keep_keyed(
            &self.parts.cards,
            cards,
            drawing,
            || card_build(built.clone(), wiring.clone()),
            |f, new| *f = new,
            cx,
        );
    }

    /// The list's panels and their issues' rows.
    fn sync_list(&mut self, page: &WeakEntity<Project>, drawing: bool, cx: &mut Context<Self>) {
        let paused = self.paused_milestones();
        let now_ms = clock::epoch_ms(cx);
        let plan = self.grouping.table().is_none().then(|| self.plan(now_ms));
        let view = &self.view;
        let issues = view.milestones.iter().flat_map(|m| &m.issues);
        let key_width = key_column(issues.clone(), cx);
        let any_agent = issues.clone().any(|i| !i.agents.is_empty());
        let selected = self.selected.clone();
        let row = |issue: &IssueSummary, moving: Option<Moving>, card: bool| RowFacts {
            issue: issue.clone(),
            selected: selected.as_ref() == Some(&issue.key),
            table: RowTable::default(),
            card,
            done: issue.status == list_state::IssueStatus::Done,
            paused: card && issue.milestone.as_ref().is_some_and(|m| paused.contains(m)),
            moving,
        };
        let (rows, panels): Listed = match (&plan, self.grouping.table()) {
            (Some(plan), _) => {
                let rows = plan
                    .rows
                    .iter()
                    .map(|i| {
                        (
                            i.key.clone(),
                            row(
                                i,
                                self.creation_mark(&i.key)
                                    .or_else(|| self.moving_of(&i.key)),
                                true,
                            ),
                        )
                    })
                    .collect();
                let panels = plan
                    .cards
                    .iter()
                    .map(|(m, card)| {
                        let facts = PanelFacts {
                            table: SharedString::from(format!("issues-{}", m.name)),
                            name: m.name.clone(),
                            due: m.due.clone(),
                            done: Some(m.done),
                            total: Some(m.total),
                            note: m.note.clone(),
                            summary: None,
                            issues: Vec::new(),
                            key_width,
                            any_agent,
                            by: None,
                            card: Some(card.clone()),
                        };
                        (m.name.clone(), facts)
                    })
                    .collect();
                (rows, panels)
            }
            (None, by) => {
                let rows = issues
                    .map(|i| (i.key.clone(), row(i, None, false)))
                    .collect();
                let by = by.unwrap_or(GroupBy::Stage);
                let all: Vec<IssueSummary> = view
                    .milestones
                    .iter()
                    .flat_map(|m| m.issues.iter().map(listed))
                    .collect();
                let facts = PanelFacts {
                    table: "issues-all".into(),
                    name: "All issues".into(),
                    due: None,
                    done: None,
                    total: all.is_empty().then_some(0),
                    note: None,
                    summary: Some(all_issues_summary(&view.milestones).into()),
                    issues: all,
                    key_width,
                    any_agent,
                    by: Some(by),
                    card: None,
                };
                (rows, vec![(SharedString::from("All issues"), facts)])
            }
        };
        let mut kept: Vec<(SharedString, Entity<Part<PanelFacts>>)> = Vec::new();
        for (name, facts) in panels {
            let mut part = self
                .parts
                .panels
                .iter()
                .find(|(n, _)| *n == name)
                .map(|(_, p)| p.clone());
            let built = page.clone();
            let rows = self.parts.rows.clone();
            let lines = self.parts.lines.clone();
            let reach = self
                .parts
                .reaches
                .borrow_mut()
                .entry(name.clone())
                .or_default()
                .clone();
            keep(
                &mut part,
                facts,
                drawing,
                Slot::Every,
                || panel_build(built, rows, lines, reach.clone()),
                cx,
            );
            if let Some(part) = part {
                reach.me.set(Some(part.entity_id()));
                kept.push((name, part));
            }
        }
        self.parts.panels = kept;
        let names: Vec<SharedString> = self.parts.panels.iter().map(|(n, _)| n.clone()).collect();
        self.parts
            .reaches
            .borrow_mut()
            .retain(|n, _| names.contains(n));
        let built = page.clone();
        keep_keyed(
            &self.parts.rows,
            rows,
            drawing,
            || row_build(built.clone()),
            |f, new| {
                f.issue = new.issue;
                f.selected = new.selected;
                f.card = new.card;
                f.done = new.done;
                f.paused = new.paused;
                f.moving = new.moving;
            },
            cx,
        );
        let (lines, filter) = match plan {
            Some(plan) => (
                plan.lines.into_iter().map(|l| (l.key.clone(), l)).collect(),
                Some(plan.filter),
            ),
            None => (Vec::new(), None),
        };
        let built = page.clone();
        keep_keyed(
            &self.parts.lines,
            lines,
            drawing,
            || line_build(built.clone()),
            |f, new| *f = new,
            cx,
        );
        match filter {
            Some(facts) => {
                let built = page.clone();
                keep(
                    &mut self.parts.filter,
                    facts,
                    drawing,
                    Slot::Cached,
                    || filter_build(built),
                    cx,
                );
            }
            None => self.parts.filter = None,
        }
    }

    /// The frame, with `nav` in the left column at the width the person left it.
    fn shell(&self, nav: impl IntoElement, page: &WeakEntity<Project>) -> AppShell {
        let width = page.clone();
        let fold = page.clone();
        let side = page.clone();
        let mut shell = AppShell::new(nav);
        if let Some(focus) = self.pane_focus() {
            shell = shell.side_focus(focus);
        }
        shell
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
                    p.changed(cx);
                })
                .ok();
            })
            .side_width(self.side_wanted(false))
            .on_side_width_change(move |width, _: &mut Window, cx: &mut App| {
                side.update(cx, |p, cx| {
                    p.set_side_width(width);
                    p.changed(cx);
                })
                .ok();
            })
    }

    /// The toast on show, over the page.
    fn toaster(&self, page: &WeakEntity<Project>) -> OverlayToaster {
        let mut toaster = OverlayToaster::new();
        if let Some(toast) = &self.toast {
            let icon = match toast.intent {
                Intent::Danger => IconName::WarningSign,
                _ => IconName::Notifications,
            };
            let page = page.clone();
            toaster = toaster.child(
                Toast::new(toast.message.clone())
                    .title(toast.title.clone())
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
        toaster
    }

    /// ManagePage, sending each change it hands back to the daemon.
    fn manage_page(&self, page: &WeakEntity<Project>) -> Option<ManagePage> {
        let open = self.manage.as_ref()?;
        let page = page.clone();
        Some(
            ManagePage::new(self.view.machine.clone())
                .focus(open.focus.clone())
                .revealed(open.revealed.clone())
                .on_change(move |change: MachineChange, _: &mut Window, cx: &mut App| {
                    page.update(cx, |p, cx| {
                        p.change_machine(change, cx);
                        cx.notify();
                    })
                    .ok();
                }),
        )
    }

    /// AddProjectDialog, while it is open.
    fn add_dialog(&self, page: &WeakEntity<Project>) -> Option<AddProjectDialog> {
        let draft = self.adding.clone()?;
        let page = page.clone();
        Some(AddProjectDialog::new(draft).is_open(true).on_event(
            move |event: &AddEvent, _: &mut Window, cx: &mut App| {
                page.update(cx, |p, cx| {
                    p.add_event(event, cx);
                    cx.notify();
                })
                .ok();
            },
        ))
    }
}

/// A handler that opens the issue whose key it is called with in the pane.
fn opener(page: &WeakEntity<Project>) -> OnSelect {
    let page = page.clone();
    Rc::new(move |key: &SharedString, _: &mut Window, cx: &mut App| {
        page.update(cx, |page, cx| {
            if page.select(key) {
                page.changed(cx);
            }
        })
        .ok();
    })
}

/// A handler that opens AddProjectDialog.
fn add_opener(page: &WeakEntity<Project>) -> impl Fn(&mut Window, &mut App) + 'static {
    let page = page.clone();
    move |_: &mut Window, cx: &mut App| {
        page.update(cx, |p, cx| {
            p.open_add();
            cx.notify();
        })
        .ok();
    }
}

/// SideNav, with each agent's row from its part in `agents`.
fn nav_build(page: WeakEntity<Project>, agents: Keyed<AgentFacts>) -> Build<NavFacts> {
    Rc::new(move |f: &NavFacts, _: &mut Window, _: &mut App| {
        if f.blank {
            return SideNav::new(Vec::new())
                .product("temet-work")
                .on_add_project(add_opener(&page))
                .into_any_element();
        }
        let choose = page.clone();
        let collapse = page.clone();
        let move_project = page.clone();
        let move_area = page.clone();
        let manage = page.clone();
        let groups = page.clone();
        let remove = page.clone();
        let works = page.clone();
        let every = page.clone();
        let area = page.clone();
        let agents = agents.clone();
        SideNav::new(f.areas.clone())
            .product("temet-work")
            .projects(f.projects.clone())
            .selected(f.selected.clone())
            .here(f.here)
            .draggable_agents(true)
            .collapsed(f.collapsed)
            .managing(f.managing)
            .menu_open(f.menu.clone())
            .all_shown(f.all)
            .on_all(move |_: &mut Window, cx: &mut App| {
                every
                    .update(cx, |p, cx| {
                        p.show_projects(None);
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_open_area(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                area.update(cx, |p, cx| {
                    p.show_projects(Some(id.clone()));
                    p.changed(cx);
                })
                .ok();
            })
            .on_add_project(add_opener(&page))
            .on_manage(move |_: &mut Window, cx: &mut App| {
                manage
                    .update(cx, |p, cx| {
                        if !p.close_manage() {
                            p.open_manage(None);
                        }
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_groups(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                groups
                    .update(cx, |p, cx| {
                        p.open_manage(Some(id.clone()));
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_work(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                works.update(cx, |p, cx| p.change_work(id, cx)).ok();
            })
            .on_remove_project(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                remove
                    .update(cx, |p, cx| {
                        p.change_machine(MachineChange::ProjectRemove { id: id.to_string() }, cx);
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_select(move |id: &SharedString, _: &mut Window, cx: &mut App| {
                choose
                    .update(cx, |p, cx| {
                        let was_managing = p.close_manage();
                        if p.choose_project(id) || was_managing {
                            p.changed(cx);
                        }
                    })
                    .ok();
            })
            .on_select_agent(agent_opener(&page))
            .on_collapsed_change(move |collapsed, _: &mut Window, cx: &mut App| {
                collapse
                    .update(cx, |p, cx| {
                        p.set_nav_collapsed(collapsed);
                        p.changed(cx);
                    })
                    .ok();
            })
            .on_move_project(
                move |id: &SharedString, to: &SideNavPlace, _: &mut Window, cx: &mut App| {
                    move_project
                        .update(cx, |p, cx| {
                            p.move_nav_project(id, to);
                            p.changed(cx);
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
                            p.changed(cx);
                        })
                        .ok();
                },
            )
            .agent_view(move |project, agent, cx| {
                view_of(&agents, &agent_key(&project.id, &agent.id), cx)
            })
            .into_any_element()
    })
}

/// A handler that opens the issue the agent whose id it is called with is on.
fn agent_opener(
    page: &WeakEntity<Project>,
) -> impl Fn(&SharedString, &mut Window, &mut App) + 'static {
    let page = page.clone();
    move |id: &SharedString, _: &mut Window, cx: &mut App| {
        page.update(cx, |p, cx| {
            let was_managing = p.close_manage();
            if p.open_agent(id) || was_managing {
                p.changed(cx);
            }
        })
        .ok();
    }
}

/// An agent's row in SideNav.
fn agent_build(page: WeakEntity<Project>) -> Build<AgentFacts> {
    Rc::new(move |f: &AgentFacts, _: &mut Window, _: &mut App| {
        side_nav::agent_row(
            &f.agent,
            f.colour,
            f.piece,
            true,
            false,
            Some(Rc::new(agent_opener(&page))),
            true,
        )
    })
}

/// The page head, with the View control and, on the list, Group by.
fn header_build(page: WeakEntity<Project>) -> Build<HeaderFacts> {
    Rc::new(move |f: &HeaderFacts, _: &mut Window, cx: &mut App| {
        let on_mode = {
            let page = page.clone();
            move |value: &SharedString, _: &mut Window, cx: &mut App| {
                if let Some(mode) = ViewMode::from_value(value) {
                    page.update(cx, |page, cx| {
                        page.set_mode(mode);
                        page.changed(cx);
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
                        page.changed(cx);
                    })
                    .ok();
                }
            }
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
                f.mode.value(),
            )
            .on_value_change(on_mode)
            .into_any_element(),
        ];
        if f.mode == ViewMode::List {
            let group = control(
                "group-by",
                Grouping::ALL
                    .into_iter()
                    .map(|g| SegmentedControlOption {
                        label: g.label().into(),
                        value: g.value().into(),
                    })
                    .collect(),
                f.grouping.value(),
            )
            .on_value_change(on_group)
            .into_any_element();
            actions.push(labelled(Some("Group by".into()), Some(group), cx).into_any_element());
        }
        actions.extend(room_actions(&f.room, &page));
        let work = f.work.clone().map(|work| {
            let page = page.clone();
            ProjectWork::new(work, move |work, _, cx| {
                page.update(cx, |p, cx| p.change_work(&work.project, cx))
                    .ok();
            })
        });
        let beside = gpui::div()
            .flex()
            .items_center()
            .gap(crate::theme::space::s6(cx))
            .child(count_view(&f.problems, &page))
            .children(work);
        PageHeader::new(f.title.clone())
            .beside(beside)
            .facts(f.facts.clone())
            .actions_label("View")
            .actions(actions)
            .into_any_element()
    })
}

/// The status row: the daemon's hold and how many agents run.
fn status_build(page: WeakEntity<Project>) -> Build<StatusFacts> {
    Rc::new(move |f: &StatusFacts, _: &mut Window, cx: &mut App| {
        let d = &f.daemon;
        let press = |command: HoldCommand| {
            let page = page.clone();
            move |_: &mut Window, cx: &mut App| {
                page.update(cx, |p, cx| {
                    p.send_hold(command, cx);
                    p.apply(cx);
                })
                .ok();
            }
        };
        let name = f.name.as_ref().map(|name| {
            let page = page.clone();
            status_items::daemon(name, move |_, cx| {
                page.update(cx, |p, cx| p.ask_daemons(DaemonsEvent::List, cx))
                    .ok();
            })
        });
        let hold = HoldControl::new(d.held)
            .name(name)
            .held_since(d.held_since.clone())
            .held_for(d.held_for.clone())
            .answering(f.answering)
            .no_board(f.no_board.clone())
            .pending(f.hold.pending)
            .failed(f.hold.failed)
            .error(f.hold.error.clone())
            .on_hold(press(HoldCommand::Hold))
            .on_resume(press(HoldCommand::Resume));
        let mut start = vec![hold.into_any_element()];
        if f.answering {
            start.push(SharedString::from(d.agents_line()).into_any_element());
        }
        let target = page.clone();
        let end = status_items::items(
            &d.status,
            &f.lights,
            f.machines_open,
            move |open, _, cx| {
                target
                    .update(cx, |page, cx| {
                        page.set_machines_open(open);
                        page.apply(cx);
                    })
                    .ok();
            },
            cx,
        );
        StatusBar::new().start(start).end(end).into_any_element()
    })
}

/// The board, with each card from its part in `cards`, drawn in the board's layout that it
/// hands them through `wiring`.
fn board_build(
    page: WeakEntity<Project>,
    cards: Keyed<CardFacts>,
    wiring: Wiring,
) -> Build<BoardFacts> {
    Rc::new(move |f: &BoardFacts, _: &mut Window, _: &mut App| {
        let moving = page.clone();
        let assigning = page.clone();
        let menus = page.clone();
        let cards = cards.clone();
        let wiring = wiring.clone();
        let open = opener(&page);
        StageBoard::new("board", f.lanes.clone())
            .columns(f.columns.clone())
            .selected(f.selected.clone())
            .pane_over(f.pane_over)
            .on_open(move |key, window, cx| open(key, window, cx))
            .on_move(move |key, stage, _: &mut Window, cx: &mut App| {
                moving
                    .update(cx, |p, cx| {
                        let target = if p.view.columns.is_none() {
                            p.view.details.get(key).and_then(|detail| {
                                detail
                                    .board_moves
                                    .iter()
                                    .find(|(lane, _)| lane == stage)
                                    .map(|(_, name)| name.clone())
                            })
                        } else {
                            p.view.details.get(key).and_then(|detail| {
                                detail
                                    .moves
                                    .iter()
                                    .find(|target| {
                                        target.strip_prefix("flow:").unwrap_or(target)
                                            == stage.as_ref()
                                    })
                                    .cloned()
                            })
                        };
                        if let Some(target) = target {
                            p.move_issue(key, &target, cx);
                            p.changed(cx);
                        }
                    })
                    .ok();
            })
            .on_assign(move |agent, key, _: &mut Window, cx: &mut App| {
                assigning
                    .update(cx, |p, cx| {
                        p.send_agent_for(key, Verb::Assign, agent, cx);
                        p.changed(cx);
                    })
                    .ok();
            })
            .menu(move |issue, dismiss, _: &mut Window, cx: &mut App| {
                let page = menus.upgrade()?;
                let detail = page.read(cx).view.details.get(&issue.key)?.clone();
                actions_for(&menus, &issue.key, issue.stage, &detail, Some(dismiss))
                    .map(IntoElement::into_any_element)
            })
            .card_view(move |issue, _, places, grab, cx| {
                wiring.replace(Some((places.clone(), grab.clone())));
                view_of(&cards, &issue.key, cx)
            })
            .into_any_element()
    })
}

/// An issue's card on the board, in the board's layout from `wiring`.
fn card_build(page: WeakEntity<Project>, wiring: Wiring) -> Build<CardFacts> {
    Rc::new(move |f: &CardFacts, _: &mut Window, _: &mut App| {
        let Some((places, grab)) = wiring.borrow().clone() else {
            return gpui::div().into_any_element();
        };
        let issue = &f.issue;
        let mut card = board_card(issue, &f.lane, f.selected, true, &places, &grab);
        let open = opener(&page);
        let key = issue.key.clone();
        card = card.on_open(move |window, cx| open(&key, window, cx));
        let assigning = page.clone();
        let key = issue.key.clone();
        let allowed = issue.assignable.clone();
        card = card
            .takes_agent(move |agent| allowed.as_ref().is_none_or(|a| a.contains(agent)))
            .on_agent_drop(move |agent, _: &mut Window, cx: &mut App| {
                assigning
                    .update(cx, |p, cx| {
                        p.send_agent_for(&key, Verb::Assign, agent, cx);
                        p.changed(cx);
                    })
                    .ok();
            });
        if f.menu {
            let menus = page.clone();
            let issue = issue.clone();
            card = card.menu(move |dismiss, _: &mut Window, cx: &mut App| {
                let detail = menus
                    .upgrade()
                    .and_then(|page| page.read(cx).view.details.get(&issue.key).cloned());
                detail
                    .and_then(|detail| {
                        actions_for(&menus, &issue.key, issue.stage, &detail, Some(dismiss))
                    })
                    .map(IntoElement::into_any_element)
                    .unwrap_or_else(|| gpui::div().into_any_element())
            });
        }
        card.into_any_element()
    })
}

/// A panel of the list, with each issue's row from its part in `rows`.
fn panel_build(
    page: WeakEntity<Project>,
    rows: Keyed<RowFacts>,
    lines: Keyed<WorkFacts>,
    reach: Rc<Reach>,
) -> Build<PanelFacts> {
    Rc::new(move |f: &PanelFacts, window: &mut Window, cx: &mut App| {
        if let Some(card) = &f.card {
            return card_view(&page, &rows, &lines, &reach, f, card, window, cx);
        }
        let mut panel = MilestonePanel::new(f.name.clone());
        if let Some(summary) = &f.summary {
            panel = panel.summary(summary.clone());
        }
        if let Some(done) = f.done {
            panel = panel.done(done);
        }
        if let Some(total) = f.total {
            panel = panel.total(total);
        }
        if f.summary.is_none() {
            panel = panel.note(f.note.clone());
        }
        if let Some(due) = &f.due {
            panel = panel.due(due.clone());
        }
        let open = opener(&page);
        let rows = rows.clone();
        let mut table = IssueTable::new(f.table.clone(), f.issues.clone())
            .key_width(f.key_width)
            .on_select(move |key, window, cx| open(key, window, cx))
            .show_agent(f.any_agent)
            .row_view(move |key, place, _: &mut Window, cx: &mut App| {
                let part = rows.borrow().get(key).cloned()?;
                if part.read(cx).facts().table != place {
                    part.update(cx, |p, _| p.sync_drawing_with(|f| f.table = place));
                }
                Some(Part::view(&part, cx))
            });
        if let Some(by) = f.by {
            table = table.group_by(by).show_milestone(true);
        }
        panel.child(table).into_any_element()
    })
}

/// A milestone's card: its head, the lines of the issues an agent works on, and the rows within
/// reach of what the window shows, with a spacer in place of the rest.
#[allow(clippy::too_many_arguments)]
fn card_view(
    page: &WeakEntity<Project>,
    rows: &Keyed<RowFacts>,
    lines: &Keyed<WorkFacts>,
    reach: &Rc<Reach>,
    f: &PanelFacts,
    card: &ListCard,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let name = card.name.clone();
    let (done, total) = (f.done.unwrap_or(0), f.total.unwrap_or(0));
    let mut el = MilestoneCard::new(name.clone())
        .words(card.words.clone())
        .due(f.due.clone())
        .done(done, total, progress(done, total))
        .folded(card.folded)
        .empty(card.empty.clone())
        .drag(drag_hook(DraggedMilestone(name.clone()), name.clone()));
    let add = page.clone();
    let target = name.clone();
    el = el.on_new_issue(move |_, cx| {
        add.update(cx, |p, cx| {
            p.open_issue(Some(&target), clock::epoch_ms(cx));
            p.changed(cx);
        })
        .ok();
    });
    let fold = page.clone();
    let folds = name.clone();
    el = el.on_fold(move |_, cx| {
        fold.update(cx, |p, cx| p.toggle_fold(&folds, cx)).ok();
    });
    let open = page.clone();
    let opens = name.clone();
    el = el.on_open(move |_, cx| {
        open.update(cx, |p, cx| {
            p.open_milestone(&opens);
            p.changed(cx);
        })
        .ok();
    });
    let menu = page.clone();
    let menus = name.clone();
    el = el.on_menu(move |at, window, cx| {
        menu.update(cx, |p, cx| {
            p.open_run_menu(&menus, at, window, cx);
            p.changed(cx);
        })
        .ok();
    });
    if let Some(run) = &card.run {
        let look = match run.state {
            RunState::WithGroup | RunState::Running => RunLook::Running,
            RunState::Paused => RunLook::Paused,
            RunState::Stopped => RunLook::Stopped,
        };
        let click = page.clone();
        let clicks = name.clone();
        el = el.run(Some(
            RunButton::new(name.clone(), look, RunSize::Card)
                .tooltip(run.tip.clone())
                .on_click(move |_, cx| {
                    click
                        .update(cx, |p, cx| {
                            p.click_run(&clicks, cx);
                            p.changed(cx);
                        })
                        .ok();
                })
                .into_any_element(),
        ));
    }
    if let Some(preview) = &card.preview {
        el = el.preview(Some((
            RunSquares::new(runs::squares(preview.until)).into_any_element(),
            RunDots::new(
                preview.until.and_then(runs::stage_of),
                runs::dots(&preview.stages, preview.until),
            )
            .into_any_element(),
        )));
    }
    let moving = page.clone();
    let target = name.clone();
    el = el.drop(drop_hook::<DraggedMilestone>(
        move |dragged, half, _, cx| {
            moving
                .update(cx, |p, cx| {
                    p.drop_milestone(&dragged.0, &target, half == Half::Lower, cx)
                })
                .ok();
        },
    ));
    let moving = page.clone();
    let target = name.clone();
    el = el.drop(drop_hook::<DraggedIssue>(move |dragged, _, _, cx| {
        moving
            .update(cx, |p, cx| p.drop_issue(&dragged.0, &target, None, cx))
            .ok();
    }));
    el = el.lines(card.lines.iter().filter_map(|k| view_of(lines, k, cx)));

    let count = card.rows.len();
    let viewport = f32::from(window.viewport_size().height);
    let range = rows_in_reach(reach.top.get(), ROW_HEIGHT, count, viewport);
    *reach.built.borrow_mut() = range.clone();
    let space = |n: usize| gpui::div().h(gpui::px(n as f32 * ROW_HEIGHT)).w_full();
    let probe = {
        let reach = reach.clone();
        gpui::canvas(
            move |bounds, window, cx| {
                let top = f32::from(bounds.top());
                let want = rows_in_reach(top, ROW_HEIGHT, count, viewport);
                if want != *reach.built.borrow() {
                    reach.top.set(top);
                    if let Some(me) = reach.me.get() {
                        window.defer(cx, move |_, cx| cx.notify(me));
                    }
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .w_full()
        .h_0()
    };
    if count > 0 {
        let mut body = gpui::div()
            .relative()
            .flex()
            .flex_col()
            .w_full()
            .child(probe);
        body = body.child(space(range.start));
        for key in &card.rows[range.clone()] {
            body =
                body.child(view_of(rows, key, cx).unwrap_or_else(|| space(1).into_any_element()));
        }
        body = body.child(space(count - range.end));
        el = el.child(body);
    }
    el.into_any_element()
}

/// An issue's row in the list.
fn row_build(page: WeakEntity<Project>) -> Build<RowFacts> {
    Rc::new(move |f: &RowFacts, _: &mut Window, cx: &mut App| {
        if f.card {
            return card_row(&page, f);
        }
        issue_row(&f.issue, f.selected, &f.table, Some(opener(&page)), cx).into_any_element()
    })
}

/// An issue's row in a milestone's card.
fn card_row(page: &WeakEntity<Project>, f: &RowFacts) -> AnyElement {
    let issue = &f.issue;
    let number = list_state::number_of(&issue.key).map_or_else(String::new, |n| n.to_string());
    let mut line = IssueLine::new(issue.key.clone(), number, issue.title.clone())
        .squares(issue.squares.clone())
        .failed(issue.failed.clone())
        .selected(f.selected)
        .done(f.done)
        .dimmed(f.paused)
        .moving(f.moving.clone());
    if issue.key.starts_with("write:") {
        if matches!(f.moving, Some(Moving::Failed(_))) {
            let (page, key) = (page.clone(), issue.key.clone());
            line = line.on_open(move |_, _, cx| {
                page.update(cx, |p, cx| {
                    p.write_again(&key, clock::epoch_ms(cx));
                    p.changed(cx);
                })
                .ok();
            });
        }
        return line.into_any_element();
    }
    let open = opener(page);
    let key = issue.key.clone();
    line = line.on_open(move |_, window, cx| open(&key, window, cx));
    if !f.done {
        line = line.drag(drag_hook(
            DraggedIssue(issue.key.clone()),
            issue.key.clone(),
        ));
    }
    let moving = page.clone();
    let target = issue.key.clone();
    line = line.drop(drop_hook::<DraggedIssue>(move |dragged, half, _, cx| {
        moving
            .update(cx, |p, cx| {
                p.drop_on_row(&dragged.0, &target, half == Half::Lower, cx)
            })
            .ok();
    }));
    line.into_any_element()
}

/// The line of an issue an agent works on.
fn line_build(page: WeakEntity<Project>) -> Build<WorkFacts> {
    Rc::new(move |f: &WorkFacts, _: &mut Window, _: &mut App| {
        let open = opener(&page);
        let key = f.key.clone();
        WorkLine::new(f.clone())
            .on_open(move |_, window, cx| open(&key, window, cx))
            .into_any_element()
    })
}

/// The search field and the status filter above the cards.
fn filter_build(page: WeakEntity<Project>) -> Build<FilterFacts> {
    Rc::new(move |f: &FilterFacts, _: &mut Window, _: &mut App| {
        let on = |page: &WeakEntity<Project>| page.clone();
        let (first, query, toggle, only, all, fold, panel) = (
            on(&page),
            on(&page),
            on(&page),
            on(&page),
            on(&page),
            on(&page),
            on(&page),
        );
        FilterBar::new(f.clone())
            .on_query(move |text, _, cx| {
                query
                    .update(cx, |p, cx| p.set_query(text.as_ref(), cx))
                    .ok();
            })
            .on_enter(move |_, cx| {
                first.update(cx, |p, cx| p.open_first_match(cx)).ok();
            })
            .on_toggle(move |status, _, cx| {
                toggle.update(cx, |p, cx| p.toggle_status(status, cx)).ok();
            })
            .on_only(move |status, _, cx| {
                only.update(cx, |p, cx| p.only_status(status, cx)).ok();
            })
            .on_show_all(move |_, cx| {
                all.update(cx, |p, cx| p.show_all_statuses(cx)).ok();
            })
            .on_fold_all(move |_, cx| {
                fold.update(cx, |p, cx| p.fold_all(cx)).ok();
            })
            .on_panel(move |open, _, cx| {
                panel.update(cx, |p, cx| p.set_status_panel(open, cx)).ok();
            })
            .into_any_element()
    })
}

/// The project's agents under their groups, for the Agents view.
fn groups_build(page: WeakEntity<Project>) -> Build<Vec<GroupListGroup>> {
    Rc::new(
        move |groups: &Vec<GroupListGroup>, _: &mut Window, _: &mut App| {
            GroupList::new(groups.clone())
                .on_select_agent(agent_opener(&page))
                .into_any_element()
        },
    )
}

/// A handler that stops the agent `id`.
fn stopper(page: &WeakEntity<Project>, id: &AgentId) -> impl Fn(&mut Window, &mut App) + 'static {
    let (page, id) = (page.clone(), SharedString::from(id.0.clone()));
    move |_, cx| {
        page.update(cx, |p, cx| {
            p.stop_agent(&id, cx);
            p.changed(cx);
        })
        .ok();
    }
}

/// The pane of the agent open beside the Agents page.
fn agent_pane_build(page: WeakEntity<Project>) -> Build<AgentSideFacts> {
    Rc::new(move |f: &AgentSideFacts, _: &mut Window, cx: &mut App| {
        let close = page.clone();
        f.pane
            .draw(
                None,
                &f.decisions,
                |_, _| {},
                move |window, cx| {
                    close.update(cx, |p, cx| p.close_pane(window, cx)).ok();
                },
                stopper(&page, &f.pane.agent.id),
                cx,
            )
            .into_any_element()
    })
}

/// The pane of the issue open in it, and the one it held before closing as it opens.
fn pane_build(page: WeakEntity<Project>, focus: FocusHandle) -> Build<PaneFacts> {
    Rc::new(move |f: &PaneFacts, _: &mut Window, cx: &mut App| {
        if let Some(agent) = &f.agent {
            let back = page.clone();
            let close = page.clone();
            return agent
                .draw(
                    Some(&f.issue.summary.key),
                    f.issue.detail.decisions.as_deref().unwrap_or_default(),
                    move |_, cx| {
                        back.update(cx, |p, cx| {
                            p.back_to_issue();
                            p.changed(cx);
                        })
                        .ok();
                    },
                    move |window, cx| {
                        close.update(cx, |p, cx| p.close_pane(window, cx)).ok();
                    },
                    stopper(&page, &agent.agent.id),
                    cx,
                )
                .into_any_element();
        }
        let pane = issue_pane(&page, f, &f.issue, true, &focus)
            .on_overturn({
                let (page, key) = (page.clone(), f.issue.summary.key.clone());
                move |id, choice, _, cx| {
                    page.update(cx, |p, cx| {
                        p.overturn(&key, id, choice, cx);
                        p.changed(cx);
                    })
                    .ok();
                }
            })
            .on_draft({
                let (page, key) = (page.clone(), f.issue.summary.key.clone());
                move |id, draft, cx| {
                    page.update(cx, |p, cx| {
                        p.draft_overturn(&key, id, draft);
                        p.apply(cx);
                    })
                    .ok();
                }
            })
            .start(f.issue.detail.start.clone().map(|(stage, barred)| {
                let (page, key) = (page.clone(), f.issue.summary.key.clone());
                let version = f.issue.detail.version;
                crate::composites::issues::stages_card::StartStage {
                    barred: barred.map(needs::barred),
                    pending: f.starting,
                    on_start: Rc::new(move |_, cx| {
                        page.update(cx, |p, cx| {
                            p.start_issue(&key, &stage, version, cx);
                            p.changed(cx);
                        })
                        .ok();
                    }),
                }
            }));
        let mut change = Change::new(
            format!("pane-change-{}", f.closes),
            f.issue.summary.key.clone(),
            pane,
        );
        if let Some(before) = &f.before {
            change = change.before(
                before.summary.key.clone(),
                issue_pane(&page, f, before, false, &focus),
            );
        }
        change.into_any_element()
    })
}

/// The pane of `shown`, as the pane's facts `f` have it. With `live`, it is the open one, with
/// what it has read, and answers the person; without, it is the one closing as another opens.
fn issue_pane(
    page: &WeakEntity<Project>,
    f: &PaneFacts,
    shown: &PaneIssue,
    live: bool,
    actions_focus: &FocusHandle,
) -> IssuePane {
    let PaneIssue {
        summary: issue,
        detail,
        card,
    } = shown;
    let reads = if live {
        f.reads.clone()
    } else {
        Default::default()
    };
    let actions = live
        .then(|| actions_for(page, &issue.key, issue.stage, detail, None))
        .flatten();
    let agents = (!detail.agents.is_empty()).then(|| {
        let action = page.clone();
        let stop = page.clone();
        crate::composites::issues::agents_card::AgentsCard::new(
            detail.agents.clone(),
            move |id, ended, _, cx| {
                if live {
                    action
                        .update(cx, |p, cx| {
                            if ended {
                                p.resume_agent(id, cx);
                            } else {
                                p.go_to_session(id, cx);
                            }
                        })
                        .ok();
                }
            },
            move |id, _, cx| {
                if live {
                    stop.update(cx, |p, cx| {
                        p.send(
                            Command::Stop {
                                agent: AgentId::new(id),
                            },
                            None,
                            cx,
                        );
                        p.changed(cx);
                    })
                    .ok();
                }
            },
        )
    });
    let mut pane = IssuePane::new(issue.key.clone(), issue.title.clone())
        .content(detail.clone(), reads, {
            let page = page.clone();
            Rc::new(move |action, _, cx| {
                page.update(cx, |p, cx| p.pane_action(action, cx)).ok();
            })
        })
        .agents(agents)
        .plan(detail.plan.clone())
        .folded(f.folded.clone())
        .stages(
            card.as_ref()
                .map(|card| stages_card(page, &issue.key, card, live).wide(f.wide)),
        )
        .decisions(detail.decisions.clone());
    if live {
        let closes = page.clone();
        pane = pane.on_close(move |window: &mut Window, cx: &mut App| {
            closes.update(cx, |p, cx| p.close_pane(window, cx)).ok();
        });
    }
    if let Some(actions) = actions {
        let page = page.clone();
        pane = pane
            .actions(actions)
            .actions_focus(actions_focus)
            .actions_open(f.actions_open)
            .on_actions(move |open, _: &mut Window, cx: &mut App| {
                page.update(cx, |p, cx| {
                    p.set_actions_open(open);
                    p.changed(cx);
                })
                .ok();
            });
    }
    pane
}

/// The Stages card of the issue `key`; with `live`, its clicks reach the page.
fn stages_card(
    page: &WeakEntity<Project>,
    key: &SharedString,
    card: &PaneCard,
    live: bool,
) -> StagesCard {
    let mut stages = StagesCard::new(key.clone(), card.facts.clone())
        .view(card.view)
        .open(card.open.clone());
    if let Some(facts) = &card.editor {
        let edits = page.clone();
        let compare = page.clone();
        let stage = facts.stage.clone();
        let compared = stage.clone();
        stages = stages.editor(
            stage.clone().into(),
            crate::composites::issues::stage_editor::StageEditor::new(
                key.clone(),
                facts.clone(),
                move |field, value, typed, _, cx| {
                    edits
                        .update(cx, |p, cx| p.edit_stage(&stage, field, value, typed, cx))
                        .ok();
                },
            )
            .on_compare(move |_, cx| {
                compare
                    .update(cx, |p, cx| p.read_stage_brief(&compared, cx))
                    .ok();
            }),
        );
    }
    if !live {
        return stages;
    }
    let (rows, views, switch, stops, notes) = (
        page.clone(),
        page.clone(),
        page.clone(),
        page.clone(),
        page.clone(),
    );
    let sessions = page.clone();
    stages
        .on_session(move |id, _, cx| {
            sessions.update(cx, |p, cx| p.go_to_session(id, cx)).ok();
        })
        .on_row(move |stage, _, cx| {
            rows.update(cx, |p, cx| {
                p.toggle_stage(stage);
                p.changed(cx);
            })
            .ok();
        })
        .on_view(move |view: StagesView, _, cx| {
            views
                .update(cx, |p, cx| {
                    p.set_stages_view(view);
                    p.changed(cx);
                })
                .ok();
        })
        .on_switch(move |_, cx| {
            switch
                .update(cx, |p, cx| {
                    p.flip_workflow(cx);
                    p.changed(cx);
                })
                .ok();
        })
        .on_stop(move |agent, _, cx| {
            stops
                .update(cx, |p, cx| {
                    p.stop_agent(agent, cx);
                    p.changed(cx);
                })
                .ok();
        })
        .on_pull(move |pull, _, cx| {
            if let Some(url) = &pull.url {
                open_url(url, cx);
            }
        })
        .on_note(move |stage, _, cx| {
            notes.update(cx, |p, cx| p.read_notes(stage, cx)).ok();
        })
}

static RENDERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many times the page has been rendered, for tests that count the work a tick does. GPUI
/// draws the page in every frame of its window, whichever part the frame is for.
pub fn renders() -> usize {
    RENDERS.load(std::sync::atomic::Ordering::Relaxed)
}

impl Render for Project {
    /// The page, which takes a folder dropped anywhere on it as one to enroll.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dropped = cx.listener(|page, paths: &gpui::ExternalPaths, _, cx| {
            if let Some(folder) = paths.paths().iter().find(|path| path.is_dir()) {
                page.enroll_folder(folder, cx);
            }
        });
        gpui::div()
            .size_full()
            .on_drop::<gpui::ExternalPaths>(dropped)
            .child(self.draw(window, cx))
    }
}

impl Project {
    fn draw(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.activation.is_none() {
            self.window_active = window.is_window_active();
            self.activation = Some(cx.observe_window_activation(window, |page, window, _| {
                page.window_active = window.is_window_active();
            }));
        }
        RENDERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.fit(window.viewport_size());
        let leaving = self.pane_leaving(cx);
        self.daemons.seen.draw();
        self.card_reads(cx);
        self.read_pane(cx);
        if self.dirty || self.parts.nav.is_none() {
            self.sync_parts(true, cx);
        }
        self.drawn_page = Some(self.page_facts());
        self.tell_follow(cx);
        self.note_pane_change(cx);
        if let (Some(pane), Some(facts)) = (&self.parts.pane, self.pane_facts(cx)) {
            pane.update(cx, |p, _| p.sync_drawing(facts));
        }
        let page = cx.entity().downgrade();
        let notice: Vec<AnyElement> = [
            (1, self.newer_build()),
            (0, self.notice.as_ref()),
            (2, self.no_projects.as_ref()),
        ]
        .into_iter()
        .filter_map(|(slot, n)| Some(self.notice_view(slot, n?, &page)))
        .collect();
        let parts = &self.parts;
        let nav = parts.nav.as_ref().map(|p| Part::view(p, cx));
        let status = parts.status.as_ref().map(|p| Part::view(p, cx));
        let add: Vec<AnyElement> = self
            .add_dialog(&page)
            .map(IntoElement::into_any_element)
            .into_iter()
            .chain(
                self.daemons_dialog(&page)
                    .map(IntoElement::into_any_element),
            )
            .collect();
        let nav = nav.unwrap_or_else(|| gpui::div().into_any_element());
        if self.blank {
            return self
                .shell(nav, &page)
                .main_when_narrow(
                    [&self.notice, &self.no_projects]
                        .into_iter()
                        .flatten()
                        .any(|n| !n.actions.is_empty()),
                )
                .status(status.unwrap_or_else(|| gpui::div().into_any_element()))
                .children(notice)
                .children(add)
                .into_any_element();
        }

        if let Some(manage) = self.manage_page(&page) {
            return self
                .shell(nav, &page)
                .status(status.unwrap_or_else(|| gpui::div().into_any_element()))
                .children(notice)
                .child(manage)
                .children(add)
                .child(self.toaster(&page))
                .into_any_element();
        }

        if !self.on_project() {
            let shell = self
                .shell(nav, &page)
                .side_leaving(leaving)
                .status(status.unwrap_or_else(|| gpui::div().into_any_element()))
                .children(notice);
            return self
                .all_page(shell, cx)
                .children(self.details_view(&page))
                .children(add)
                .child(self.toaster(&page))
                .into_any_element();
        }

        let board = self.mode == ViewMode::Board;
        let editing = self.editing();
        let mut shell = self
            .shell(nav, &page)
            .side_width(self.side_wanted(editing))
            .side_leaving(leaving)
            .status(status.unwrap_or_else(|| gpui::div().into_any_element()))
            .side_over(board || editing)
            .side_editor(editing)
            .children(notice)
            .children(parts.header.as_ref().map(|p| Part::view(p, cx)))
            .children(parts.problems.as_ref().map(|p| Part::view(p, cx)));
        match self.mode {
            ViewMode::Board => {
                if let Some(board) = &parts.board {
                    shell = shell.wide_child(Part::view(board, cx));
                }
            }
            ViewMode::Agents => {
                if let Some(groups) = &parts.groups {
                    shell = shell.child(Part::view(groups, cx));
                }
            }
            ViewMode::List => {
                if self.grouping.table().is_none() {
                    let mut list = gpui::div().flex().flex_col().gap(gpui::px(10.));
                    for (_, panel) in &parts.panels {
                        list = list.child(Part::view(panel, cx));
                    }
                    let mut column = gpui::div().flex().flex_col().gap(gpui::px(12.));
                    column = column.children(parts.filter.as_ref().map(|p| Part::view(p, cx)));
                    if parts.panels.is_empty() {
                        column = column.child(
                            crate::components::labels::text::Text::new(
                                crate::components::labels::text::TextRole::Muted,
                            )
                            .px(gpui::px(10.))
                            .child(self.nothing()),
                        );
                    }
                    list = list.child(self.creation_foot(&page, cx));
                    shell = shell.child(column.child(list.px(gpui::px(10.))));
                } else {
                    for (_, panel) in &parts.panels {
                        shell = shell.child(Part::view(panel, cx));
                    }
                }
            }
        }

        if let Some(form) = self.issue_form(&page) {
            shell = shell.side(form);
        } else if let (Some(_), Some(pane)) = (self.shown(), &parts.pane) {
            shell = shell.side_fit(Part::view(pane, cx));
        } else if let Some(milestone) = &parts.milestone {
            shell = shell.side_fit(Part::view(milestone, cx));
        }

        let toaster = self.toaster(&page);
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
            .children(self.details_view(&page))
            .children(add)
            .children(self.run_menu_view(&page))
            .child(toaster)
            .into_any_element()
    }
}

impl Project {
    fn read_pane(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.selected.clone() else {
            return;
        };
        let Some(detail) = self.detail_of(&key) else {
            return;
        };
        let Some(id) = detail.id.clone() else {
            return;
        };
        if self.sender.is_none() || self.agent_pane.is_some() {
            return;
        }
        let (version, pull) = (detail.updated_ms, detail.pull.is_some());
        let now = clock::epoch_ms(cx);
        self.pane_reads.open(id, now);
        for kind in crate::pane_reads::ReadKind::ALL {
            if !pull
                && matches!(
                    kind,
                    crate::pane_reads::ReadKind::Ci | crate::pane_reads::ReadKind::Files
                )
            {
                continue;
            }
            if let Some(command) = self.pane_reads.ask(kind, now, version, false, None) {
                self.send_pane_read(kind, command, false, cx);
            }
        }
    }

    fn send_pane_read(
        &mut self,
        kind: crate::pane_reads::ReadKind,
        command: Command,
        append: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(sender) = self.sender.clone() else {
            return;
        };
        let id = self.pane_reads.id.clone();
        let generation = self.pane_generation;
        let task = sender(command, cx);
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |page, cx| {
                if page.pane_reads.id != id || page.pane_generation != generation {
                    return;
                }
                let next = page.pane_reads.answered(kind, answer, append);
                page.dirty = true;
                page.apply(cx);
                if let Some(command) = next {
                    page.send_pane_read(kind, command, true, cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn read_pane_notes(
        &mut self,
        stage: Option<String>,
        kind: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.pane_reads.id.clone() else {
            return;
        };
        let Some(sender) = self.sender.clone() else {
            return;
        };
        let generation = self.pane_generation;
        let task = sender(
            Command::Notes {
                issue: Some(id.clone()),
                kind,
                stage,
                search: None,
                project: None,
                after: None,
            },
            cx,
        );
        cx.spawn(async move |page, cx| {
            let answer = task.await;
            page.update(cx, |p, cx| {
                if p.pane_reads.id.as_ref() == Some(&id) && p.pane_generation == generation {
                    p.pane_reads.expanded = Some(("Notes".into(), answer.unwrap_or_else(|e| e)));
                    p.dirty = true;
                    p.changed(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn pane_action(
        &mut self,
        action: crate::composites::issues::pane_parts::Action,
        cx: &mut Context<Self>,
    ) {
        use crate::composites::issues::pane_parts::Action;
        match action {
            Action::OpenIssue(key) => {
                self.select(&key);
            }
            Action::Retry(kind) | Action::Earlier(kind) => {
                let earlier = matches!(action, Action::Earlier(_));
                let before = earlier
                    .then(|| {
                        self.pane_reads
                            .data::<temet_work_view::pane::TimelineRead>(kind)
                            .and_then(|p| p.before)
                    })
                    .flatten();
                let version = self
                    .selected
                    .as_ref()
                    .and_then(|k| self.view.details.get(k))
                    .and_then(|d| d.updated_ms);
                if let Some(command) =
                    self.pane_reads
                        .ask(kind, clock::epoch_ms(cx), version, true, before)
                {
                    self.send_pane_read(kind, command, earlier, cx);
                }
            }
            Action::Fold(title) => self.toggle_section(&title),
            Action::Expand(title, text) => self.pane_reads.expanded = Some((title, text)),
            Action::CloseText => self.pane_reads.expanded = None,
            Action::About(about, words) => {
                let detail = self
                    .selected
                    .as_ref()
                    .and_then(|key| self.view.details.get(key));
                if let Some(id) = about.strip_prefix("note:") {
                    let note = detail
                        .and_then(|d| d.notes.iter().find(|n| n.id == id))
                        .cloned();
                    if let Some(note) = note {
                        self.pane_action(Action::Note(note), cx);
                    } else {
                        self.read_pane_notes(None, None, cx);
                    }
                } else if let Some(id) = about.strip_prefix("agent:") {
                    self.go_to_session(id, cx);
                    if self.agent_pane.is_none() {
                        self.set_stages_view(StagesView::StartOrder);
                        self.pane_reads.expanded = Some(("Run".into(), words));
                    }
                } else if let Some(step) = about.strip_prefix("step:") {
                    let stage = self
                        .selected
                        .as_ref()
                        .and_then(|key| self.cards.get(key))
                        .and_then(|c| c.read.as_ref())
                        .and_then(|r| match r {
                            crate::stages::Read::Workflow { steps, .. } => steps
                                .iter()
                                .find(|s| s.step.to_string() == step)
                                .map(|s| SharedString::from(s.stage.clone())),
                            _ => None,
                        });
                    if let Some(stage) = stage {
                        if self.stage_open().as_ref() != Some(&stage) {
                            self.toggle_stage(&stage);
                        }
                    } else {
                        self.pane_reads.expanded = Some(("Stage".into(), words));
                    }
                } else if let Some(number) = about.strip_prefix("message:") {
                    let text = detail
                        .and_then(|d| d.messages.iter().find(|m| m.n.to_string() == number))
                        .map(|m| m.text.clone())
                        .unwrap_or(words);
                    self.pane_reads.expanded = Some(("Message".into(), text));
                }
            }
            Action::Note(note) => {
                self.pane_reads.expanded = Some((note.kind.clone(), note.text.clone()));
                if note.cut {
                    self.read_pane_notes(note.stage, Some(note.kind), cx);
                }
            }

            Action::Picker | Action::RetryPicker => {
                self.pane_reads.picker_open =
                    matches!(action, Action::RetryPicker) || !self.pane_reads.picker_open;
                if self.pane_reads.picker_open && !self.pane_reads.picker_pending {
                    let repo = self
                        .selected
                        .as_ref()
                        .and_then(|k| self.view.details.get(k))
                        .and_then(|d| d.labels_repo.clone());
                    if let Some(repo) = repo
                        && let Some(sender) = self.sender.clone()
                    {
                        self.pane_reads.picker_pending = true;
                        self.pane_reads.label_version = None;
                        self.pane_reads.picker_error = None;
                        let id = self.pane_reads.id.clone();
                        let generation = self.pane_generation;
                        let task = sender(Command::Repo { repo }, cx);
                        cx.spawn(async move |page, cx| {
                            let answer = task.await.and_then(|s| {
                                serde_json::from_str::<temet_work_view::Reply>(&s)
                                    .map_err(|e| e.to_string())
                            });
                            page.update(cx, |p, cx| {
                                if p.pane_reads.id != id || p.pane_generation != generation {
                                    return;
                                }
                                p.pane_reads.picker_pending = false;
                                match answer {
                                    Ok(temet_work_view::Reply::Repo { state }) => {
                                        let number =
                                            id.as_ref().and_then(|id| id.key.parse::<u64>().ok());
                                        let issue = ["issues", "closed"]
                                            .into_iter()
                                            .flat_map(|key| {
                                                state[key].as_array().into_iter().flatten()
                                            })
                                            .find(|issue| {
                                                number.is_some()
                                                    && issue["number"].as_u64() == number
                                            });
                                        if let Some(issue) = issue {
                                            p.pane_reads.label_version =
                                                serde_json::from_value(issue["version"].clone())
                                                    .ok();
                                            p.pane_reads.label_base = issue["labels"]
                                                .as_array()
                                                .into_iter()
                                                .flatten()
                                                .filter_map(|label| {
                                                    label
                                                        .as_str()
                                                        .or_else(|| label["name"].as_str())
                                                })
                                                .map(String::from)
                                                .collect();
                                        }
                                        p.pane_reads.labels = state["labels"]
                                            .as_array()
                                            .into_iter()
                                            .flatten()
                                            .filter_map(|l| {
                                                Some(temet_work_view::pane::Label {
                                                    name: l["name"].as_str()?.into(),
                                                    colour: l["color"]
                                                        .as_str()
                                                        .unwrap_or_default()
                                                        .into(),
                                                })
                                            })
                                            .collect();
                                        if p.pane_reads.label_version.is_some() {
                                            use crate::pane_reads::ReadKind;
                                            if let Some(mut read) = p
                                                .pane_reads
                                                .data::<temet_work_view::pane::IssueRead>(
                                                ReadKind::Issue,
                                            ) {
                                                read.meta.labels = p
                                                    .pane_reads
                                                    .label_base
                                                    .iter()
                                                    .map(|name| {
                                                        p.pane_reads
                                                            .labels
                                                            .iter()
                                                            .find(|label| &label.name == name)
                                                            .cloned()
                                                            .unwrap_or_else(|| {
                                                                temet_work_view::pane::Label {
                                                                    name: name.clone(),
                                                                    colour: String::new(),
                                                                }
                                                            })
                                                    })
                                                    .collect();
                                                if let Some(state) =
                                                    p.pane_reads.reads.get_mut(&ReadKind::Issue)
                                                {
                                                    state.value = serde_json::to_value(read).ok();
                                                }
                                            }
                                        }
                                    }
                                    Ok(_) => {
                                        p.pane_reads.picker_error =
                                            Some("The repository returned no labels".into())
                                    }
                                    Err(why) => p.pane_reads.picker_error = Some(why),
                                }
                                p.dirty = true;
                                p.changed(cx);
                            })
                            .ok();
                        })
                        .detach();
                    }
                }
            }
            Action::Label(name) => {
                use temet_work_view::{version::Guard, write::Write};
                if self.pane_reads.write_pending
                    || self.pane_reads.picker_pending
                    || self.sender.is_none()
                {
                    return;
                }
                let Some(version) = self.pane_reads.label_version.clone() else {
                    self.pane_reads.picker_error =
                        Some("The repository has not returned this issue's version".into());
                    self.dirty = true;
                    self.changed(cx);
                    return;
                };
                let repo = self
                    .selected
                    .as_ref()
                    .and_then(|key| self.view.details.get(key))
                    .and_then(|detail| detail.labels_repo.clone());
                let Some(id) = self.pane_reads.id.clone() else {
                    return;
                };
                let (Some(repo), Ok(issue)) = (repo, id.key.parse()) else {
                    return;
                };
                let mut labels = self.pane_reads.label_base.clone();
                if let Some(index) = labels.iter().position(|label| label == &name) {
                    labels.remove(index);
                } else if self
                    .pane_reads
                    .labels
                    .iter()
                    .any(|label| label.name == name)
                {
                    labels.push(name);
                } else {
                    return;
                }
                static WRITE_ID: std::sync::atomic::AtomicU64 =
                    std::sync::atomic::AtomicU64::new(0);
                let write_id = format!(
                    "pane-{}-{}-{}",
                    std::process::id(),
                    clock::epoch_ms(cx),
                    WRITE_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                );
                self.pane_reads.write_pending = true;
                self.pane_reads.label_write = Some(Command::Write {
                    guard: Guard {
                        expect: Some(version),
                        force: false,
                    },
                    repo,
                    id: write_id,
                    write: Write::Labels { issue, labels },
                });
                self.reconcile_label_write(cx);
            }
        }
        self.dirty = true;
        self.changed(cx);
    }

    /// Checks the outstanding label write using its original command.
    pub fn reconcile_label_write(&mut self, cx: &mut Context<Self>) {
        use temet_work_view::{Reply, write::Progress};
        let (Some(command @ Command::Write { id, .. }), Some(sender)) =
            (self.pane_reads.label_write.as_ref(), &self.sender)
        else {
            return;
        };
        let write_id = id.clone();
        let task = sender(command.clone(), cx);
        cx.spawn(async move |page, cx| {
            let answer = task
                .await
                .and_then(|text| serde_json::from_str::<Reply>(&text).map_err(|e| e.to_string()));
            page.update(cx, |page, cx| {
                let result = match answer {
                    Ok(Reply::Write { id, progress }) if id == write_id => match progress {
                        Progress::Pending => return,
                        Progress::Done { .. } => Ok(()),
                        Progress::Failed { why, .. } => Err(why),
                    },
                    Err(why) => Err(why),
                    Ok(_) => Err("The write returned no result".into()),
                };
                page.label_write_finished(&write_id, result, cx);
            })
            .ok();
        })
        .detach();
    }

    /// Applies the terminal status of a command the pane sent.
    pub fn command_progress(
        &mut self,
        progress: &temet_work_view::follow::CommandProgress,
        cx: &mut Context<Self>,
    ) {
        use temet_work_view::follow::CommandState;
        let result = match &progress.state {
            CommandState::Pending => return,
            CommandState::Done => Ok(()),
            CommandState::Refused { why, .. } => Err(why.clone()),
        };
        if self.move_progress(&progress.id, &result) {
            self.dirty = true;
            self.changed(cx);
        }
        self.label_write_finished(&progress.id, result, cx);
    }

    fn label_write_finished(
        &mut self,
        id: &str,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if !matches!(&self.pane_reads.label_write, Some(Command::Write { id: pending, .. }) if pending == id)
        {
            return;
        }
        self.pane_reads.label_write = None;
        self.pane_reads.write_pending = false;
        self.pane_reads.label_version = None;
        match result {
            Ok(()) => {
                use crate::composites::issues::pane_parts::Action;
                if self.pane_reads.picker_open {
                    self.pane_action(Action::RetryPicker, cx);
                }
            }
            Err(why) => self.pane_reads.picker_error = Some(why),
        }
        self.dirty = true;
        self.changed(cx);
    }
}
