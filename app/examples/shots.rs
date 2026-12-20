//! Draws the window offscreen with GPUI's headless renderer and writes each shot as a PNG. Run
//! it with `cargo run --example shots --features shots -- DIR [NAME...]`. `page-` shots draw the
//! sample, `live-` shots the view fixture, `real-` shots the view `SHOTS_VIEW` names, `part-` one part.

use std::io::Write;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext, Context, Font, FontWeight, HeadlessAppContext, IntoElement,
    ParentElement, Render, SharedString, Styled, Window, div, font, point, px, size,
};
use gpui_component::Root;
use temet_work_app::assets::{self, Assets};
use temet_work_app::components::Intent;
use temet_work_app::components::controls::form_group::FormGroup;
use temet_work_app::components::controls::input_group::{InputGroup, Size as InputSize};
use temet_work_app::components::controls::radio_group::{Radio, RadioGroup};
use temet_work_app::components::controls::text_area::TextArea;
use temet_work_app::components::labels::icon::IconName;
use temet_work_app::components::labels::stage_square::{SquareLook, SquareSize, StageSquare};
use temet_work_app::components::labels::stage_tag::{Stage, StageTag};
use temet_work_app::components::labels::state_mark::{AgentState, StateMark};
use temet_work_app::components::labels::status_tag::{Status, StatusTag};
use temet_work_app::components::labels::tag::Tag;
use temet_work_app::components::nav::agent_row::{
    AgentRow, ContextFill, Minute, SharedFolder, Used,
};
use temet_work_app::components::surfaces::app_shell::AppShell;
use temet_work_app::components::surfaces::cut_panel::CutPanel;
use temet_work_app::composites::board::stage_board::{BoardIssue, BoardLane, StageBoard};
use temet_work_app::composites::daemon::problem_list::{
    Problem as ListProblem, ProblemList, Scope as ProblemScope,
};
use temet_work_app::composites::decisions::decision_row::{
    Decision, DecisionOption, DecisionRow, OverturnDraft, UndoCost,
};
use temet_work_app::composites::decisions::needs_you::NeedsYou;
use temet_work_app::composites::issues::check_list::{CheckList, PlanCheck};
use temet_work_app::composites::issues::issue_actions::{IssueActions, IssueActionsAgent};
use temet_work_app::composites::issues::issue_card::{IssueCard, IssueCardAgent};
use temet_work_app::composites::issues::issue_pane::{
    IssueDecision, IssuePane, IssuePlan, IssuePullRequest,
};
use temet_work_app::composites::issues::issue_table::{GroupBy, IssueSummary, IssueTable};
use temet_work_app::composites::issues::refine_dialog::{RefineCheck, RefineDialog};
use temet_work_app::composites::milestones::meter_list::{MeterList, MeterListItem};
use temet_work_app::composites::milestones::milestone_panel::MilestonePanel;
use temet_work_app::composites::navigation::group_list::{
    GroupList, GroupListAgent, GroupListGroup,
};
use temet_work_app::composites::navigation::side_nav::{
    SideNav, SideNavAgent, SideNavArea, SideNavGroup, SideNavProject,
};
use temet_work_app::composites::projects::add_project_dialog::{AddDraft, AddScreen, Answers};
use temet_work_app::daemon::{Problem, Recovery};
use temet_work_app::pages::project::{Grouping, Project, Screen, ViewMode};
use temet_work_app::{launch, sample, theme, view_map};
use temet_work_view::View;
use temet_work_view::files::{self, RepoSays};
use temet_work_view::model::Step;
use temet_work_view::role_choice::Offer;

/// The view fixture the live shots draw: Discworld data from the core's tests.
const FIXTURE: &str = include_str!("../../crates/view/tests/fixtures/view.json");
/// The fixture's latest change and five minutes on: the clock the shots use.
const NOW_MS: u64 = 1_795_001_200_000;
/// A minute after the fixture's view was taken (`as_of_ms`, 1795002040000): the Agents shot's
/// clock, so its series has moved on one minute and its times in state are those of the view.
const AGENTS_NOW_MS: u64 = 1_795_002_100_000;
const SOCKET: &str = "/run/user/1000/temet-work.sock";

/// One of the radar page's shots, as the Project page draws it: the shot's id, whether the
/// daemon runs, and the page's View, Group by, the issue open in the pane.
struct PageStory {
    id: &'static str,
    running: bool,
    mode: ViewMode,
    grouping: Grouping,
    selected: Option<&'static str>,
    /// Add project, open on the screen this gives.
    adding: Option<fn() -> AddDraft>,
    /// Manage in place of the project, opened for the project this names.
    managing: Option<Option<&'static str>>,
    /// The project whose SideNav menu is open.
    menu: Option<&'static str>,
    /// The daemon's answer shown in the Toast, or its refusal.
    answer: Option<Result<&'static str, &'static str>>,
    /// The Manage row whose Remove shows, as if the pointer were on it.
    reveal: Option<&'static str>,
}

const fn story(id: &'static str) -> PageStory {
    PageStory {
        id,
        running: false,
        mode: ViewMode::List,
        grouping: Grouping::Milestone,
        selected: Some("clacks#212"),
        adding: None,
        managing: None,
        menu: None,
        answer: None,
        reveal: None,
    }
}

/// An Add project shot: the page with its pane closed, and the dialog over it.
const fn adding(id: &'static str, draft: fn() -> AddDraft) -> PageStory {
    PageStory {
        selected: None,
        adding: Some(draft),
        ..story(id)
    }
}

/// The page shots, each with its View, Group by and issue.
const PAGES: &[PageStory] = &[
    PageStory {
        mode: ViewMode::Board,
        selected: Some("clacks#219"),
        ..story("board")
    },
    PageStory {
        mode: ViewMode::Board,
        running: true,
        selected: Some("clacks#219"),
        ..story("board-agents-running")
    },
    PageStory {
        mode: ViewMode::Board,
        selected: None,
        ..story("board-pane-closed")
    },
    story("radar"),
    PageStory {
        running: true,
        ..story("agents-running")
    },
    PageStory {
        grouping: Grouping::Stage,
        ..story("grouped-by-stage")
    },
    PageStory {
        grouping: Grouping::Group,
        ..story("grouped-by-group")
    },
    PageStory {
        selected: None,
        ..story("pane-closed")
    },
    PageStory {
        ..story("plan-checks")
    },
    PageStory {
        selected: None,
        managing: Some(None),
        ..story("manage")
    },
    PageStory {
        selected: None,
        managing: Some(Some("ankh")),
        ..story("manage-project")
    },
    PageStory {
        selected: None,
        menu: Some("clacks"),
        ..story("manage-menu")
    },
    PageStory {
        selected: None,
        managing: Some(None),
        answer: Some(Ok("removed agent quick from the machine file")),
        ..story("manage-answer")
    },
    PageStory {
        selected: None,
        managing: Some(None),
        answer: Some(Err(
            "agent steady is named by group grand-trunk; give the group another agent first",
        )),
        ..story("manage-refused")
    },
    PageStory {
        selected: None,
        managing: Some(None),
        reveal: Some("agent-quick"),
        ..story("manage-remove")
    },
    adding("add-project-source", add_source),
    adding("add-project-read", add_read),
    adding("add-project-read-repository", add_read_repository),
    adding("add-project-questions", add_questions),
    adding(
        "add-project-questions-existing-agent",
        add_questions_existing_agent,
    ),
    adding(
        "add-project-questions-existing-group",
        add_questions_existing,
    ),
    adding("add-project-questions-refused", add_questions_refused),
    adding("add-project-files", add_files),
    adding("add-project-added", add_added),
    adding("add-project-refused", add_refused),
];

/// The repository the Add project shots add, a Python project with CI and no project file, and
/// the person's checkout of it.
const ROTA: &str = "github:ankh-morpork/rota";
const FOLDER: &str = "/home/vimes/src/rota";

/// What `read_repo` gives for the checkout at `FOLDER`, with the group and agent of the machine
/// file the sample's daemon holds ([`printed`]).
fn rota_in_folder() -> RepoSays {
    RepoSays {
        repo: ROTA.into(),
        id: "rota".into(),
        tracker: "github".into(),
        ci: true,
        setup: Some("uv sync".into()),
        lock_file: Some("uv.lock".into()),
        has_file: false,
        path: Some(FOLDER.into()),
        groups: vec!["grand-trunk".into()],
        agents: vec!["steady".into()],
        no_effort: vec!["gemini".into()],
        offers: offers(),
        lacks: None,
        files: None,
        enrolled: None,
        defaults: None,
    }
}

/// The programs of a build with the models and efforts each takes.
fn offers() -> Vec<Offer> {
    [
        (
            "claude",
            "opus sonnet haiku claude-*",
            "low medium high xhigh max",
        ),
        ("codex", "gpt-6-luna gpt-6-astra", "low medium high xhigh"),
        ("gemini", "gemini-2.5-pro", ""),
        ("opencode", "", "low medium high"),
        ("agy", "", ""),
    ]
    .map(|(runtime, models, efforts)| Offer {
        runtime: runtime.into(),
        models: models.split_whitespace().map(Into::into).collect(),
        efforts: efforts.split_whitespace().map(Into::into).collect(),
    })
    .into()
}

/// What `read_repo` gives for `ROTA` with no checkout here: its name alone, nothing read, and
/// the machine file's group and agent.
fn rota_unread() -> RepoSays {
    RepoSays {
        repo: ROTA.into(),
        id: "rota".into(),
        tracker: "github".into(),
        groups: vec!["grand-trunk".into()],
        agents: vec!["steady".into()],
        offers: offers(),
        ..RepoSays::default()
    }
}

fn answered(pairs: &[(&'static str, &str)]) -> Answers {
    pairs
        .iter()
        .map(|(flag, text)| (*flag, SharedString::from(text.to_string())))
        .collect()
}

/// Add project as it opens.
fn add_source() -> AddDraft {
    AddDraft::default()
}

/// The folder read: what its checkout says.
fn add_read() -> AddDraft {
    AddDraft {
        source: FOLDER.into(),
        read: Some((FOLDER.into(), rota_in_folder())),
        answers: answered(&[("id", "rota")]),
        ..AddDraft::default()
    }
}

/// The repository read with no checkout here.
fn add_read_repository() -> AddDraft {
    AddDraft {
        source: ROTA.into(),
        read: Some((ROTA.into(), rota_unread())),
        answers: answered(&[("id", "rota")]),
        ..AddDraft::default()
    }
}

/// The questions for the repository with no checkout here, joining a new group with a new
/// agent: every question, the effort left out.
fn add_questions() -> AddDraft {
    AddDraft {
        screen: AddScreen::Questions,
        answers: answered(&[
            ("path", FOLDER),
            ("id", "rota"),
            ("authors", "3"),
            ("group", "night-watch"),
            ("does", "refine, author, review"),
            ("agent", "deep"),
            ("runtime", "claude"),
            ("model", "opus"),
        ]),
        ..add_read_repository()
    }
}

/// The questions for the repository with no checkout here, joining a new group whose agent the
/// machine file lists: no runtime, model or effort.
fn add_questions_existing_agent() -> AddDraft {
    AddDraft {
        screen: AddScreen::Questions,
        answers: answered(&[
            ("path", FOLDER),
            ("authors", "3"),
            ("group", "night-watch"),
            ("does", "refine, author, review"),
            ("agent", "steady"),
        ]),
        ..add_read_repository()
    }
}

/// The questions for the folder joining a group the machine file lists, with an answer add
/// would refuse.
fn add_questions_existing() -> AddDraft {
    AddDraft {
        screen: AddScreen::Questions,
        answers: answered(&[("id", "rota"), ("authors", "0"), ("group", "grand-trunk")]),
        ..add_read()
    }
}

/// Next refused: the machine file lists the id answered, and its field is marked.
fn add_questions_refused() -> AddDraft {
    AddDraft {
        screen: AddScreen::Questions,
        answers: answered(&[("id", "clacks"), ("authors", "3"), ("group", "grand-trunk")]),
        not_done: Some(
            "/home/vimes/.config/temet-work/config.toml lists project clacks already; give \
             another with --id"
                .into(),
        ),
        ..add_read()
    }
}

/// Both files as `temet-work add --print` prints them for the folder joining a new group: the
/// machine file as the sample's daemon would hold it, then rota, its agent and its group, as
/// `add` appends them.
fn printed() -> String {
    let clacks = files::write_machine_project(&files::MachineProject {
        id: "clacks".into(),
        repo: "github:grand-trunk/clacks".into(),
        path: "/home/vimes/src/clacks".into(),
        authors: files::Authors::Worktrees(2),
        start_paused: true,
    });
    let steady = files::write_agent(&files::NewAgent {
        id: "steady".into(),
        runtime: "claude".into(),
        model: "sonnet".into(),
        effort: Some("medium".into()),
    });
    let trunk = files::write_group(&files::NewGroup {
        id: "grand-trunk".into(),
        projects: vec!["clacks".into()],
        does: vec![Step::Refine, Step::Author, Step::Review, Step::Arbitrate],
        agent: "steady".into(),
    });
    let rota = files::write_machine_project(&files::MachineProject {
        id: "rota".into(),
        repo: ROTA.into(),
        path: FOLDER.into(),
        authors: files::Authors::Worktrees(3),
        start_paused: true,
    });
    let deep = files::write_agent(&files::NewAgent {
        id: "deep".into(),
        runtime: "claude".into(),
        model: "opus".into(),
        effort: Some("high".into()),
    });
    let watch = files::write_group(&files::NewGroup {
        id: "night-watch".into(),
        projects: vec!["rota".into()],
        does: vec![Step::Refine, Step::Author, Step::Review],
        agent: "deep".into(),
    });
    let project = files::write_project(&files::ProjectAnswers {
        tracker: None,
        ci: true,
        setup: Some("uv sync".into()),
    });
    format!(
        "# {} of the repository\n{project}\n# {}\n{clacks}\n{steady}\n{trunk}\n{rota}\n{deep}\n{watch}",
        files::File::Project.path(),
        files::File::Machine.path(),
    )
}

/// The last screen: both files as Add would write them.
fn add_files() -> AddDraft {
    AddDraft {
        screen: AddScreen::Files,
        files: Some(printed().into()),
        answers: answered(&[
            ("id", "rota"),
            ("authors", "3"),
            ("group", "night-watch"),
            ("does", "refine, author, review"),
            ("agent", "deep"),
            ("runtime", "claude"),
            ("model", "opus"),
            ("effort", "high"),
        ]),
        ..add_read()
    }
}

/// Add done: what the daemon did, over the files it wrote. The checkout was there, so nothing
/// was cloned.
fn add_added() -> AddDraft {
    AddDraft {
        done: Some(
            "opened https://github.example.com/ankh-morpork/rota/pull/1, adding \
             .temet-work/config.toml; it applies once it merges\n\
             added project rota to /home/vimes/.config/temet-work/config.toml"
                .into(),
        ),
        ..add_files()
    }
}

/// Add refused: the push of the project file's branch failed, worded as `add` words it; the
/// files stay.
fn add_refused() -> AddDraft {
    AddDraft {
        not_done: Some("git -C failed: fatal: Could not read from remote repository.".into()),
        ..add_files()
    }
}

/// What a `live-` or `real-` shot draws.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// The fixture view, as a daemon sends it.
    Live,
    /// The fixture view, stale: the last ask got no answer.
    Stale,
    /// The sample's world of three projects.
    World,
    /// The view in the JSON file `SHOTS_VIEW` names, with the first issue that has review rounds
    /// selected. These shots are skipped when the variable is not set.
    File,
}

/// A `live-` or `real-` shot: its name, theme, the page's View and selected issue (none closes
/// the pane), its source and its clock.
struct Shot {
    creating: bool,
    name: &'static str,
    theme: &'static str,
    mode: ViewMode,
    selected: Option<&'static str>,
    source: Source,
    /// The page in the main column.
    screen: fn() -> Screen,
    now: u64,
    /// Whether the sample's problems are added, and whether their list is open.
    problems: Option<bool>,
}

const fn shot(name: &'static str, theme: &'static str, source: Source) -> Shot {
    Shot {
        creating: false,
        name,
        theme,
        mode: ViewMode::List,
        selected: Some("watch#4"),
        source,
        screen: Screen::default,
        now: NOW_MS,
        problems: None,
    }
}

/// A shot of a page across every project of the sample's world.
const fn world(name: &'static str, theme: &'static str, screen: fn() -> Screen) -> Shot {
    Shot {
        selected: None,
        screen,
        now: sample::NOW_MS,
        ..shot(name, theme, Source::World)
    }
}

fn all_projects() -> Screen {
    Screen::Projects { area: None }
}

fn all_agents() -> Screen {
    Screen::Agents
}

fn one_area() -> Screen {
    Screen::Projects {
        area: Some("ankh-morpork".into()),
    }
}

/// A [`world`] shot with the sample's 97 problems, their list `open` or not.
const fn problems(
    name: &'static str,
    theme: &'static str,
    screen: fn() -> Screen,
    open: bool,
) -> Shot {
    Shot {
        problems: Some(open),
        ..world(name, theme, screen)
    }
}

const SHOTS: &[Shot] = &[
    problems("problems-all-dark", "dark", all_projects, false),
    problems("problems-all-open-dark", "dark", all_projects, true),
    problems("problems-area-open-light", "light", one_area, true),
    problems("problems-agents-open-dark", "dark", all_agents, true),
    problems("problems-project-dark", "dark", Screen::default, false),
    Shot {
        selected: Some("ankh-morpork/guild#3"),
        ..problems("problems-project-open-dark", "dark", Screen::default, true)
    },
    problems("problems-project-cleared", "dark", Screen::default, true),
    problems("problems-all-details", "dark", all_projects, true),
    problems(
        "problems-project-light-details",
        "light",
        Screen::default,
        true,
    ),
    Shot {
        mode: ViewMode::Board,
        selected: Some("ankh-morpork/guild#3"),
        ..problems("problems-board-open-light", "light", Screen::default, true)
    },
    world("live-dark-1440-all-projects", "dark", all_projects),
    world("live-light-1440-all-projects", "light", all_projects),
    world("live-dark-1440-all-agents", "dark", all_agents),
    world("live-light-1440-all-agents", "light", all_agents),
    Shot {
        creating: true,
        selected: None,
        ..shot("live-dark-1440-new-issue", "dark", Source::Live)
    },
    Shot {
        creating: true,
        selected: None,
        ..shot("live-light-1440-new-issue", "light", Source::Live)
    },
    shot("live-dark-1440", "dark", Source::Live),
    shot("live-light-1440", "light", Source::Live),
    Shot {
        selected: Some("watch#5"),
        ..shot("live-dark-1440-checks", "dark", Source::Live)
    },
    Shot {
        mode: ViewMode::Board,
        selected: None,
        ..shot("live-dark-1440-board", "dark", Source::Live)
    },
    Shot {
        mode: ViewMode::Board,
        selected: None,
        ..shot("live-light-1440-board", "light", Source::Live)
    },
    Shot {
        mode: ViewMode::Agents,
        selected: None,
        now: AGENTS_NOW_MS,
        ..shot("live-dark-1440-agents", "dark", Source::Live)
    },
    shot("live-stale-dark-1440", "dark", Source::Stale),
    shot("live-stale-light-1440", "light", Source::Stale),
    shot("live-dark-1440-machines", "dark", Source::Live),
    shot("live-light-1440-machines", "light", Source::Live),
    shot("real-dark-1440", "dark", Source::File),
    shot("real-light-1440", "light", Source::File),
    Shot {
        selected: None,
        screen: all_projects,
        ..shot("real-dark-1440-all-projects", "dark", Source::File)
    },
    Shot {
        mode: ViewMode::Board,
        ..shot("real-dark-1440-board", "dark", Source::File)
    },
];

fn main() -> gpui::Result<()> {
    if let Some(code) = launch::with_text_rendering() {
        std::process::exit(code);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(dir) = args.first() else {
        anyhow_exit("usage: shots DIR [NAME...]");
    };
    let only = &args[1..];
    let wanted = |name: &str| {
        only.is_empty()
            || only
                .iter()
                .any(|o| o == name || name.starts_with(&format!("{o}--")))
    };
    for page_story in PAGES {
        let widths: &[f32] = if page_story.mode == ViewMode::Board {
            &[1440., 1214., 1755.]
        } else {
            &[1440.]
        };
        for (theme_name, width) in ["dark", "light"]
            .into_iter()
            .flat_map(|t| widths.iter().map(move |w| (t, *w)))
        {
            let at = if width == 1440. {
                String::new()
            } else {
                format!("-{width}")
            };
            let name = format!(
                "page-pages-temet-work-radar--{}-{theme_name}{at}",
                page_story.id
            );
            if !wanted(&name) {
                continue;
            }
            let (mut cx, faces) = headless(theme_name)?;
            cx.update(|cx| cx.set_reduce_motion(true));
            let window = cx.open_window(size(px(width), px(900.)), |window, cx| {
                let page = cx.new(|_| {
                    let view = if page_story.running {
                        sample::running_view()
                    } else {
                        sample::project_view()
                    };
                    let mut page = Project::new(view, page_story.selected.map(Into::into));
                    page.set_mode(page_story.mode);
                    page.set_grouping(page_story.grouping);
                    page.set_adding(page_story.adding.map(|draft| draft()));
                    if let Some(focus) = page_story.managing {
                        page.open_manage(focus.map(Into::into));
                    }
                    if let Some(row) = page_story.reveal {
                        page.reveal_manage_remove(row);
                    }
                    if let Some(id) = page_story.menu {
                        page.open_project_menu(id);
                    }
                    if let Some(answer) = page_story.answer {
                        page.sent(answer.map(String::from).map_err(String::from));
                    }
                    page
                });
                cx.new(|cx| Root::new(page, window, cx))
            })?;
            capture(&mut cx, window.into(), dir, &name, &faces)?;
        }
    }
    for (state, theme_name, width) in DAEMONS {
        let name = format!("daemons-{state}-{theme_name}-{width}");
        if !wanted(&name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        cx.update(|cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(
                sample::NOW_MS,
            ));
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(size(px(*width), px(700.)), |window, cx| {
            let page = cx.new(|_| second_daemon(state));
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, &name, &faces)?;
    }
    for (name, theme_name) in [
        ("live-dark-1440-milestones", "dark"),
        ("live-light-1440-milestones", "light"),
    ] {
        if !wanted(name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        still(&mut cx);
        let window = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
            let page = cx.new(|_| milestones_page());
            page.update(cx, |page, cx| {
                page.toggle_fold("Soul Cake", cx);
                page.toggle_status(temet_work_app::list_state::IssueStatus::Busy, cx);
                page.set_status_panel(true, cx);
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    for (name, theme_name, menu) in [
        ("live-dark-1440-milestone-page", "dark", false),
        ("live-dark-1440-milestone-menu", "dark", true),
        ("live-light-1440-milestone-page", "light", false),
        ("live-light-1440-milestone-menu", "light", true),
    ] {
        if !wanted(name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        cx.update(|cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(
                RUN_NOW_MS,
            ));
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
            let page = cx.new(|_| milestones_page());
            page.update(cx, |page, cx| {
                page.close();
                let hogswatch = "Hogswatch".into();
                if menu {
                    page.open_run_menu(&hogswatch, point(px(MENU_X), px(MENU_Y)), window, cx);
                    page.run_menu_cursor(Some(2));
                } else {
                    page.open_milestone(&hogswatch);
                }
                page.apply(cx);
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        cx.advance_clock(std::time::Duration::from_millis(500));
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    for (name, theme_name, pane) in [
        ("live-dark-1440-agents-card", "dark", false),
        ("live-light-1440-agents-card", "light", false),
        ("live-dark-1440-agent-pane", "dark", true),
        ("live-light-1440-agent-pane", "light", true),
    ] {
        if !wanted(name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        cx.update(|cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(
                sample::NOW_MS,
            ));
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
            let page = cx.new(|_| {
                let view = sample::agents_project_view();
                let agent = view.details["watch#14"].agents[0].clone();
                let mut page = Project::new(view, Some("watch#14".into()));
                if pane {
                    page.show_agent_screen(agent, sample::AGENT_SCREEN.into());
                }
                page
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    let stages: [(&str, &str, &str, f32, Option<&str>); 8] = [
        (
            "live-dark-1440-stage-editor",
            "dark",
            "watch#14",
            1440.,
            Some("review"),
        ),
        (
            "live-light-1440-stage-editor",
            "light",
            "watch#14",
            1440.,
            Some("review"),
        ),
        (
            "live-dark-1440-stage-editor-narrow",
            "dark",
            "watch#14",
            360.,
            Some("review"),
        ),
        (
            "live-dark-1440-stages-workflow",
            "dark",
            "watch#14",
            1440.,
            None,
        ),
        (
            "live-light-1440-stages-workflow",
            "light",
            "watch#14",
            1440.,
            None,
        ),
        (
            "live-dark-1440-stages-loop",
            "dark",
            "watch#12",
            1440.,
            Some("in_review"),
        ),
        (
            "live-light-1440-stages-loop",
            "light",
            "watch#12",
            1440.,
            Some("in_review"),
        ),
        (
            "live-dark-1440-stages-narrow",
            "dark",
            "watch#14",
            1280.,
            None,
        ),
    ];
    for (name, theme_name, key, width, open) in stages {
        if !(wanted(name)
            || only.iter().any(|o| o == "live-dark-1440-stages")
            || (name.contains("stage-editor")
                && only.iter().any(|o| o == "live-dark-1440-stage-editor")))
        {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        cx.update(|cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(
                sample::NOW_MS,
            ));
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(size(px(width), px(900.)), |window, cx| {
            let page = cx.new(|_| {
                let mut page = Project::new(sample::stages_project_view(), Some(key.into()));
                page.set_reader(|command, _| gpui::Task::ready(sample::stages_answer(&command)));
                if let Some(stage) = open {
                    page.toggle_stage(&stage.into());
                }
                page
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    for (name, theme_name, width) in [
        ("live-dark-1440-pane", "dark", 1440.),
        ("live-light-1440-pane", "light", 1440.),
        ("live-dark-1440-pane-narrow", "dark", 360.),
    ] {
        if !wanted(name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        still(&mut cx);
        let window = cx.open_window(size(px(width), px(2200.)), |window, cx| {
            let page = cx.new(|_| {
                let mut page = Project::new(
                    sample::pane_project_view(),
                    Some("ankh-morpork/watch#12".into()),
                );
                page.set_reader(|command, _| gpui::Task::ready(sample::stages_answer(&command)));
                page.set_sender(|command, _| gpui::Task::ready(sample::pane_answer(&command)));
                page
            });
            page.update(cx, |p, cx| p.apply(cx));
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    let name = "live-dark-1440-start-narrow";
    if wanted(name) {
        let (mut cx, faces) = headless("dark")?;
        cx.update(|cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(
                sample::NOW_MS,
            ));
            cx.set_reduce_motion(true);
        });
        let window = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
            let page = cx.new(|_| {
                let mut view = sample::stages_project_view();
                let detail = view.details.get_mut("watch#14").expect("the issue");
                detail.start = Some(("merge".into(), None));
                let mut page = Project::new(view, Some("watch#14".into()));
                page.set_reader(|command, _| gpui::Task::ready(sample::stages_answer(&command)));
                page.set_side_width(Some(px(320.)));
                page
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    for (name, theme_name, width, gone_ms) in [
        ("live-dark-1440-room", "dark", 1440., None),
        ("live-light-1440-room", "light", 1440., None),
        ("live-dark-1440-room-narrow", "dark", 900., None),
        ("live-dark-1440-room-closed", "dark", 1440., Some(1_000)),
        ("live-dark-1440-room-leaving", "dark", 1440., Some(140)),
    ] {
        if !wanted(name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        still(&mut cx);
        let mut shown = None;
        let window = cx.open_window(size(px(width), px(900.)), |window, cx| {
            let page = cx.new(|_| {
                let view = sample::pane_project_view();
                let mut page = Project::new(view, Some("ankh-morpork/watch#12".into()));
                page.set_mode(ViewMode::Board);
                page.set_reader(|command, _| gpui::Task::ready(sample::stages_answer(&command)));
                page.set_sender(|command, _| gpui::Task::ready(sample::pane_answer(&command)));
                page.set_side_width(Some(px(640.)));
                for section in ["Agents", "Changed files"] {
                    page.toggle_section(&section.into());
                }
                page
            });
            page.update(cx, |p, cx| p.apply(cx));
            shown = Some(page.clone());
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        if let (Some(ms), Some(page)) = (gone_ms, shown) {
            let frame = |window: &mut Window, cx: &mut App| window.draw(cx).clear(cx);
            cx.update_window(window.into(), |_, window, cx| {
                frame(window, cx);
                page.update(cx, |p, cx| p.close_pane(window, cx));
                frame(window, cx);
            })?;
            cx.advance_clock(std::time::Duration::from_millis(ms));
        }
        capture(&mut cx, window.into(), dir, name, &faces)?;
    }
    for s in SHOTS {
        if !wanted(s.name) {
            continue;
        }
        let text = match s.source {
            Source::File => match std::env::var("SHOTS_VIEW") {
                Ok(path) => std::fs::read_to_string(path)?,
                Err(_) => continue,
            },
            _ => FIXTURE.to_string(),
        };
        let (mut cx, faces) = headless(s.theme)?;
        still(&mut cx);
        let mut fixture: View = match s.source {
            Source::World => sample::world(),
            _ => serde_json::from_str(&text).expect("the view parses"),
        };
        if !matches!(s.source, Source::File | Source::World) {
            fixture.projects.retain(|p| p.id.0 == "watch");
            sample::status(&mut fixture, s.now, s.name.ends_with("-machines"));
        }
        if s.problems.is_some() {
            sample::add_problems(&mut fixture);
        }
        if s.creating {
            fixture.projects[0].tracker_id = Some("github".into());
            fixture.writes.push(temet_work_view::view::WriteLine {
                id: "boots".into(),
                project: temet_work_view::ids::ProjectId::new("watch"),
                kind: "issue".into(),
                title: "Replace the night watch boots".into(),
                milestone: Some(temet_work_view::ids::MilestoneId::new("The Clacks")),
                state: temet_work_view::view::WriteState::Pending,
            });
        }
        let chosen = fixture
            .issues
            .iter()
            .find(|i| !i.reviews.is_empty())
            .or(fixture.issues.first())
            .map(|i| i.id.clone());
        let selected = match (s.source, chosen) {
            (Source::File, Some(key)) if s.selected.is_some() => Some(key),
            _ => s.selected.map(str::to_string),
        };
        if matches!((s.screen)(), Screen::Projects { .. }) {
            let all = temet_work_view::follow::Snapshot::of(&fixture, 0);
            fixture = all.heard_by(&Default::default()).view();
        }
        let path = std::path::Path::new(SOCKET);
        let window = cx.open_window(size(px(1440.), px(900.)), |window, cx| {
            let page = cx.new(|_| {
                let mut page = Project::blank(None);
                let problem = match s.source {
                    Source::Stale => Some(Problem::NoAnswer {
                        within: std::time::Duration::from_secs(5),
                    }),
                    _ => None,
                };
                view_map::show(&mut page, Some(&fixture), problem.as_ref(), path, s.now);
                match &selected {
                    Some(key) => {
                        page.select(&key.clone().into());
                    }
                    None => page.close(),
                }
                page.set_machines_open(s.name.ends_with("-machines"));
                page.set_mode(s.mode);
                match (s.screen)() {
                    Screen::Projects { area } => page.show_projects(area),
                    Screen::Agents => page.show_agents(),
                    Screen::Project => {}
                }
                page.set_problems_open(s.problems == Some(true));
                if s.name.ends_with("-cleared") {
                    let reports: Vec<u64> = page.problems().skip(2).map(|p| p.report).collect();
                    page.clear_problems(&reports);
                    page.toggle_cleared();
                }
                if s.name.ends_with("-details") {
                    if page.screen() == &Screen::Project {
                        let all = temet_work_view::follow::Snapshot::of(&fixture, 0);
                        page.set_open_issues(view_map::open_issues(&all));
                    }
                    let first = page.problems().next().map(|p| p.report);
                    page.open_problem_details(first.expect("a problem"), None);
                }
                if s.creating {
                    page.set_issue_draft(temet_work_app::composites::issues::new_issue_form::Draft {
                        title:"Light the route to Pseudopolis Yard".into(),
                        body:"Check the lamps along Treacle Mine Road before dusk. Record any that need new glass.".into(),
                        milestone:Some("The Clacks".into()),..Default::default()
                    });
                }
                page
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, s.name, &faces)?;
    }
    for &(state, theme_name, width, height) in RECOVERY {
        let name = format!("recovery-{state}-{theme_name}-{width}");
        if !wanted(&name) {
            continue;
        }
        let (mut cx, faces) = headless(theme_name)?;
        cx.update(|cx| cx.set_reduce_motion(true));
        let (board, problem, recovery) = recovery(state);
        let path = std::path::Path::new(SOCKET);
        let window = cx.open_window(size(px(width), px(height)), |window, cx| {
            let page = cx.new(|_| {
                let mut page = Project::blank(None);
                view_map::show_with(
                    &mut page,
                    board.as_ref(),
                    None,
                    problem.as_ref(),
                    path,
                    sample::NOW_MS,
                    &recovery,
                );
                page.close();
                page.show_projects(None);
                page.set_on_notice(|_, _| {});
                page.set_details_open(state.ends_with("details"));
                page
            });
            cx.new(|cx| Root::new(page, window, cx))
        })?;
        capture(&mut cx, window.into(), dir, &name, &faces)?;
    }
    for (id, story, height) in PARTS.iter().chain(FORM_PARTS) {
        for theme_name in ["dark", "light"] {
            let name = format!("part-{id}-{theme_name}");
            if !wanted(&name) {
                continue;
            }
            let (mut cx, faces) = headless(theme_name)?;
            cx.update(|cx| cx.set_reduce_motion(true));
            let window = cx.open_window(size(px(1440.), px(*height)), |window, cx| {
                let gallery = cx.new(|_| Gallery { story: *story });
                cx.new(|cx| Root::new(gallery, window, cx))
            })?;
            capture(&mut cx, window.into(), dir, &name, &faces)?;
        }
    }
    Ok(())
}

/// The `recovery-` shots: the state, the theme and the window's size.
const RECOVERY: &[(&str, &str, f32, f32)] = &[
    ("waiting", "dark", 1214., 500.),
    ("stopped", "dark", 1440., 500.),
    ("stopped", "light", 1440., 500.),
    ("stopped", "dark", 400., 500.),
    ("stopped-details", "dark", 1214., 500.),
    ("stopped-details", "light", 400., 700.),
    ("starting", "dark", 1214., 500.),
    ("failed", "light", 1214., 500.),
    ("setup", "dark", 1440., 900.),
    ("setup", "light", 1755., 900.),
    ("setup", "dark", 400., 1100.),
    ("custom", "dark", 760., 500.),
    ("old-daemon", "dark", 1214., 500.),
    ("old-app", "dark", 1214., 500.),
    ("old-app-installed", "light", 760., 500.),
    ("partial", "dark", 1440., 900.),
    ("partial-installed", "light", 1440., 900.),
    ("no-projects", "dark", 1214., 500.),
    ("no-projects", "light", 400., 500.),
    ("no-projects-partial", "dark", 1440., 500.),
    ("no-projects-lost", "light", 1214., 500.),
    ("stale", "dark", 1440., 900.),
    ("stale", "light", 760., 900.),
];

/// The board, the problem and what a person can do in the [`RECOVERY`] state `state`.
fn recovery(state: &str) -> (Option<View>, Option<Problem>, Recovery) {
    use temet_work_app::daemon::{Limits, NewerApp, Place, Start};
    use temet_work_app::setup::{Setup, State, Step};
    let stopped = Problem::NoSocket {
        path: SOCKET.into(),
    };
    let installed = || {
        Some(NewerApp {
            path: "/home/vimes/.local/bin/temet-work-app".into(),
            build: "5c4b1e77a0d24f3e9b61".into(),
        })
    };
    let local = Recovery {
        place: Place::Local,
        tries: 4,
        ..Recovery::default()
    };
    let ready = Recovery {
        start: Start::Ready,
        ..local.clone()
    };
    let too_old = Problem::AppTooOld {
        why: "invalid type: sequence, expected a map".into(),
    };
    let why = || "cannot connect to the database at localhost:5432: connection refused".to_string();
    let limits = Limits {
        left_out: ["semaphore".to_string()].into(),
        ..Limits::default()
    };
    match state {
        "waiting" => (None, None, Recovery::default()),
        "stopped" | "stopped-details" => (None, Some(stopped), ready),
        "starting" => (
            None,
            Some(stopped),
            Recovery {
                start: Start::Starting,
                ..local
            },
        ),
        "failed" => (
            None,
            Some(stopped),
            Recovery {
                failure: Some(why()),
                ..ready
            },
        ),
        "setup" => {
            let step = |name, state, found: &str, command: Option<&str>| Step {
                name,
                state,
                found: found.into(),
                command: command.map(String::from),
            };
            let steps = vec![
                step(
                    "Daemon",
                    State::Ready,
                    "0.1.0-alpha.1 (5c4b1e77a0d2), ~/.local/bin/temet-workd",
                    None,
                ),
                step(
                    "Command line",
                    State::Differs,
                    "0.1.0-alpha.1 (9b61f3e0c4aa), ~/.local/bin/temet-work. The daemon is another \
                     build.",
                    None,
                ),
                step(
                    "Machine file",
                    State::Ready,
                    "~/.config/temet-work/config.toml",
                    None,
                ),
                step(
                    "Database",
                    State::Missing,
                    "No database is chosen. This starts one in Docker or Podman.",
                    Some("temet-work database start"),
                ),
                step(
                    "Service",
                    State::Missing,
                    "systemd stopped it after too many failed starts. Run this once the cause is \
                     fixed.",
                    Some("systemctl --user reset-failed temet-workd.socket temet-workd.service"),
                ),
                step(
                    "Last start",
                    State::Told,
                    &format!("It failed: {}", why()),
                    Some("temet-work check"),
                ),
            ];
            let recovery = Recovery {
                failure: Some(why()),
                setup: Some(Setup {
                    service: true,
                    steps,
                    ..Setup::default()
                }),
                ..ready
            };
            (None, Some(stopped), recovery)
        }
        "custom" => (None, Some(stopped), Recovery::default()),
        "old-daemon" => (None, Some(Problem::DaemonTooOld), local),
        "old-app" => (None, Some(too_old), local),
        "old-app-installed" => (
            None,
            Some(too_old),
            Recovery {
                daemon_build: installed().map(|app| app.build),
                newer_app: installed(),
                ..local
            },
        ),
        "partial" | "partial-installed" => (
            Some(sample::world()),
            None,
            Recovery {
                limits,
                tries: 0,
                newer_app: installed().filter(|_| state.ends_with("installed")),
                ..local
            },
        ),
        "no-projects" | "no-projects-partial" | "no-projects-lost" => {
            let mut empty = sample::world();
            empty.projects.clear();
            empty.agents.clear();
            empty.held = true;
            empty.held_since = Some(sample::NOW_MS - 12 * 60_000);
            let lost = state.ends_with("lost");
            let recovery = if state.ends_with("partial") {
                Recovery {
                    limits,
                    tries: 0,
                    ..local
                }
            } else if lost {
                ready
            } else {
                Recovery::default()
            };
            (Some(empty), lost.then_some(stopped), recovery)
        }
        "stale" => (Some(sample::world()), Some(stopped), ready),
        other => anyhow_exit(&format!("no recovery state {other}")),
    }
}

/// A window on a daemon a person added: what it shows, the theme and the width.
const DAEMONS: &[(&str, &str, f32)] = &[
    ("list", "dark", 1440.),
    ("list", "light", 400.),
    ("session", "dark", 1440.),
    ("session", "light", 1440.),
    ("stop-failed", "dark", 1440.),
    ("gone", "dark", 1440.),
];

/// The Agents page of the window on the daemon Readers, in the [`DAEMONS`] state `state`.
fn second_daemon(state: &str) -> Project {
    use temet_work_app::composites::daemon::daemons_dialog::{DaemonEntry, DaemonsDraft};
    let view = sample::world();
    let gone = Problem::NoSocket {
        path: "/run/user/1000/readers/daemon.sock".into(),
    };
    let mut page = Project::blank(None);
    page.show_agents();
    page.set_daemon_name("Readers", |_, _| {});
    view_map::show(
        &mut page,
        Some(&view),
        (state == "gone").then_some(&gone),
        std::path::Path::new("/run/user/1000/readers/daemon.sock"),
        sample::NOW_MS,
    );
    let blocked = view
        .agents
        .iter()
        .find(|a| a.state == temet_work_view::view::StateWord::Blocked)
        .expect("a blocked agent")
        .clone();
    let entry = |name: &str, socket: &str, here: bool| DaemonEntry {
        name: name.to_string().into(),
        socket: socket.into(),
        here,
        open: name == "Default",
        added: name != "Default",
    };
    match state {
        "list" => page.set_daemons(Some(DaemonsDraft {
            entries: vec![
                entry("Default", SOCKET, false),
                entry("Readers", "/run/user/1000/readers/daemon.sock", true),
                entry("Branch try", "/srv/ankh/try/daemon.sock", false),
            ],
            name: "Clacks".into(),
            socket: "clacks.sock".into(),
            problem: Some("The socket is a path that starts with /.".into()),
        })),
        "session" => page.show_agent_screen(blocked, sample::AGENT_SCREEN.into()),
        "stop-failed" => {
            let id = blocked.id.0.clone().into();
            page.show_agent_screen(blocked, sample::AGENT_SCREEN.into());
            page.stop_answered(&id, Err("the runner did not answer".into()));
        }
        _ => {}
    }
    page
}

/// Where the run menu's top left is in those shots: the lower edge of Hogswatch's head.
const MENU_X: f32 = 470.;
const MENU_Y: f32 = 311.;

/// The clock of the milestone run shots: 28 Nov 2026 15:30 UTC, the day the sample's clock is on.
const RUN_NOW_MS: u64 = 1_795_879_800_000;
/// When Hogswatch was run and Soul Cake paused in those shots: 14:02 UTC.
const RUN_SINCE_MS: u64 = 1_795_874_520_000;
/// The pause set for Hogswatch in those shots: 18:00 UTC.
const RUN_PAUSE_MS: u64 = 1_795_888_800_000;

/// The milestone list: a folded card with its work list, an open card with a selected row, a
/// milestone that is all done and one with no issue yet.
fn milestones_page() -> Project {
    use std::collections::BTreeMap;
    use temet_work_app::components::labels::status_tag::Status;
    use temet_work_app::components::lists::work_line::WorkFacts;
    use temet_work_app::list_state::IssueStatus;
    use temet_work_app::pages::project::{
        FactValue, IssueDetail, IssueFact, Milestone, ProjectView,
    };
    use temet_work_view::milestone_run::{Action, MilestoneRun, Pending, RunState};
    let repo = "ankh-morpork/watch";
    let issue = |n: u64, title: &str, milestone: &str, stage, status| IssueSummary {
        squares: temet_work_app::components::lists::issue_line::loop_squares(stage, status),
        failed: None,
        key: format!("{repo}#{n}").into(),
        title: title.to_string().into(),
        stage,
        group: None,
        milestone: Some(milestone.to_string().into()),
        agents: Vec::new(),
        updated: "".into(),
        decisions: 0,
        status,
    };
    let work =
        |n: u64, title: &str, stage, round, agent: &str, state, rank, worked: &str| WorkFacts {
            key: format!("{repo}#{n}").into(),
            number: n.to_string().into(),
            title: title.to_string().into(),
            stage,
            round,
            agent: agent.to_string().into(),
            runtime: Some("claude".into()),
            agents: 1,
            worked: worked.to_string().into(),
            state,
            since_at: Some("14:02".into()),
            rank,
        };
    let milestone = |name: &str, done, total, issues: Vec<IssueSummary>, work| Milestone {
        name: name.to_string().into(),
        due: Some("12 Dec".into()),
        done,
        total,
        note: None,
        taken: true,
        issues,
        work,
        run: Default::default(),
    };
    let soul = vec![
        issue(
            11,
            "Ring the bell at the Watch House",
            "Soul Cake",
            Stage::Fixing,
            IssueStatus::Busy,
        ),
        issue(
            12,
            "Mend the kettle in the guardroom",
            "Soul Cake",
            Stage::InReview,
            IssueStatus::NeedsYou,
        ),
        issue(
            13,
            "Count the lamps on Cable Street",
            "Soul Cake",
            Stage::Working,
            IssueStatus::Busy,
        ),
        issue(
            14,
            "Sweep the yard",
            "Soul Cake",
            Stage::Ready,
            IssueStatus::NotStarted,
        ),
    ];
    let soul_work = vec![
        work(
            12,
            "Mend the kettle in the guardroom",
            Stage::InReview,
            1,
            "reviewer-4",
            Status::Blocked,
            0,
            "6m",
        ),
        work(
            11,
            "Ring the bell at the Watch House",
            Stage::Fixing,
            2,
            "author-7",
            Status::Running,
            1,
            "14m",
        ),
        work(
            13,
            "Count the lamps on Cable Street",
            Stage::Working,
            0,
            "author-9",
            Status::Idle,
            2,
            "2h",
        ),
    ];
    let hog = vec![
        issue(
            21,
            "Hang the holly over the gate",
            "Hogswatch",
            Stage::Working,
            IssueStatus::Busy,
        ),
        issue(
            22,
            "Light the lamps on Short Street",
            "Hogswatch",
            Stage::Merging,
            IssueStatus::Between,
        ),
        issue(
            23,
            "Send word to the Lancre towers",
            "Hogswatch",
            Stage::Ready,
            IssueStatus::NotStarted,
        ),
        issue(
            24,
            "Bake the Hogswatch pudding",
            "Hogswatch",
            Stage::New,
            IssueStatus::Waits,
        ),
        issue(
            25,
            "Polish the helmets",
            "Hogswatch",
            Stage::Refining,
            IssueStatus::Between,
        ),
    ];
    let hog_work = vec![work(
        21,
        "Hang the holly over the gate",
        Stage::Working,
        0,
        "author-3",
        Status::Running,
        1,
        "3m",
    )];
    let mut view = ProjectView {
        project: repo.into(),
        title: repo.into(),
        milestones: vec![
            milestone("Soul Cake", 3, 7, soul, soul_work),
            milestone("Hogswatch", 5, 10, hog, hog_work),
            milestone("Cable Street", 4, 4, Vec::new(), Vec::new()),
            milestone("Small Gods", 0, 0, Vec::new(), Vec::new()),
        ],
        issues_url: Some("https://github.example.com/ankh-morpork/watch/issues".into()),
        ..Default::default()
    };
    let (soul_cake, hogswatch) = (0, 1);
    view.milestones[soul_cake].run = MilestoneRun {
        revision: 0,
        state: RunState::Paused,
        since_ms: Some(RUN_SINCE_MS),
        until: None,
        until_stage: None,
        pending: BTreeMap::new(),
    };
    view.milestones[hogswatch].run = MilestoneRun {
        revision: 0,
        state: RunState::Running,
        since_ms: Some(RUN_SINCE_MS),
        until: None,
        until_stage: None,
        pending: BTreeMap::from([(
            Action::Pause,
            Pending {
                at_ms: RUN_PAUSE_MS,
                until: None,
                until_stage: None,
            },
        )]),
    };
    view.details.insert(
        format!("{repo}#24").into(),
        IssueDetail {
            facts: vec![IssueFact {
                label: "Waits for".into(),
                value: FactValue::Keys(vec![format!("{repo}#22").into()]),
            }],
            ..Default::default()
        },
    );
    Project::new(view, Some(format!("{repo}#22").into()))
}

/// With `SHOTS_STILL=MS`, fixes the clock at MS milliseconds since 1970 and reduces motion, so
/// two runs of a shot draw the same pixels.
fn still(cx: &mut HeadlessAppContext) {
    if let Some(ms) = std::env::var("SHOTS_STILL")
        .ok()
        .and_then(|v| v.parse().ok())
    {
        cx.update(|cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(ms));
            cx.set_reduce_motion(true);
        });
    }
}

/// A headless app with the faces registered and `theme_name` in force; also says which faces
/// it found.
fn headless(theme_name: &str) -> gpui::Result<(HeadlessAppContext, String)> {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let mut cx = HeadlessAppContext::with_platform(
        text,
        Arc::new(Assets),
        gpui_platform::current_headless_renderer,
    );
    let faces = cx.update(|cx| -> gpui::Result<String> {
        gpui_component::init(cx);
        cx.text_system().add_fonts(assets::faces())?;
        theme::apply(cx, theme_name).map_err(std::io::Error::other)?;
        let at = |weight: f32| {
            cx.text_system().resolve_font(&Font {
                weight: FontWeight(weight),
                ..font("Archivo")
            })
        };
        let weights = [at(400.), at(600.), at(700.)];
        let distinct = weights[0] != weights[1] && weights[1] != weights[2];
        Ok(format!(
            "text {}, code {}, Archivo 400/600/700 distinct faces: {distinct}",
            theme::text::family(cx),
            theme::text::code_family(cx)
        ))
    })?;
    Ok((cx, faces))
}

/// Draws the window's frames and writes the last as a PNG. The issue tables and check lists
/// measure their width in the first frame and draw to it in the next.
fn capture(
    cx: &mut HeadlessAppContext,
    window: gpui::AnyWindowHandle,
    dir: &str,
    name: &str,
    faces: &str,
) -> gpui::Result<()> {
    cx.simulate_window_scale_factor_change(window, 1.);
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| window.draw(cx).clear(cx))?;
    }
    cx.run_until_parked();
    let image = cx.capture_screenshot(window)?;
    let path = format!("{dir}/{name}.png");
    write_png(&path, image.width(), image.height(), image.as_raw())?;
    println!("{path}: {}x{}; {faces}", image.width(), image.height());
    Ok(())
}

/// A part, with its sample args, that a `part-` shot draws.
#[derive(Clone, Copy, PartialEq)]
enum Story {
    StageTagAllStages,
    StageTagWithRound,
    TagIntents,
    CheckListDefault,
    CheckListFailedAndTimed,
    CheckListNoChecks,
    CheckListNotRunYet,
    CheckListLongChecks,
    CutPanelPadded,
    CutPanelAttention,
    CutPanelHere,
    CutPanelHereWithAttention,
    CutPanelMachinesWithOneHere,
    /// One of the form parts (`FORM_PARTS`).
    Form(Form),
    IssuePaneDecisions,
    IssuePanePlan,
    IssuePanePullRequest,
    IssuePaneFactsOnly,
    IssuePaneNoDecisions,
    IssuePaneInTheShell,
    SideNavProjects,
    SideNavFoldedProject,
    SideNavFoldedArea,
    SideNavNoAreas,
    SideNavColours,
    SideNavRail,
    IssueTableByStageWithMilestone,
    MilestonePanelNotTaken,
    ProblemListDefault,
    IssueActionsInPane,
    IssueCardDefault,
    IssueCardQuiet,
    IssueCardSelected,
    IssueCardWithMenu,
    StageBoardDefault,
    AgentRowFull,
    AgentRowNarrow,
    StageSquareAllStages,
    StageSquareMoving,
    StateMarkAllStates,
}

/// Each part shot: its id, the part, and the frame's height.
const PARTS: &[(&str, Story, f32)] = &[
    ("temet-stagetag--all-stages", Story::StageTagAllStages, 120.),
    ("temet-stagetag--with-round", Story::StageTagWithRound, 120.),
    ("temet-tag--intents", Story::TagIntents, 120.),
    ("temet-checklist--default", Story::CheckListDefault, 300.),
    (
        "temet-checklist--failed-and-timed",
        Story::CheckListFailedAndTimed,
        300.,
    ),
    ("temet-checklist--no-checks", Story::CheckListNoChecks, 300.),
    (
        "temet-checklist--not-run-yet",
        Story::CheckListNotRunYet,
        300.,
    ),
    (
        "temet-checklist--long-checks",
        Story::CheckListLongChecks,
        420.,
    ),
    ("temet-cutpanel--padded", Story::CutPanelPadded, 220.),
    ("temet-cutpanel--attention", Story::CutPanelAttention, 220.),
    ("temet-cutpanel--here", Story::CutPanelHere, 220.),
    (
        "temet-cutpanel--here-with-attention",
        Story::CutPanelHereWithAttention,
        220.,
    ),
    (
        "temet-cutpanel--machines-with-one-here",
        Story::CutPanelMachinesWithOneHere,
        220.,
    ),
    (
        "temet-issuepane--decisions",
        Story::IssuePaneDecisions,
        760.,
    ),
    ("temet-issuepane--plan", Story::IssuePanePlan, 560.),
    (
        "temet-issuepane--pull-request",
        Story::IssuePanePullRequest,
        420.,
    ),
    (
        "temet-issuepane--facts-only",
        Story::IssuePaneFactsOnly,
        320.,
    ),
    (
        "temet-issuepane--no-decisions",
        Story::IssuePaneNoDecisions,
        400.,
    ),
    (
        "temet-issuepane--in-the-shell",
        Story::IssuePaneInTheShell,
        900.,
    ),
    ("temet-sidenav--projects", Story::SideNavProjects, 760.),
    (
        "temet-sidenav--folded-project",
        Story::SideNavFoldedProject,
        760.,
    ),
    ("temet-sidenav--folded-area", Story::SideNavFoldedArea, 760.),
    ("temet-sidenav--no-areas", Story::SideNavNoAreas, 760.),
    ("temet-sidenav--colours", Story::SideNavColours, 760.),
    ("temet-sidenav--rail", Story::SideNavRail, 760.),
    (
        "temet-issuetable--by-stage-with-milestone",
        Story::IssueTableByStageWithMilestone,
        460.,
    ),
    (
        "temet-milestonepanel--not-taken",
        Story::MilestonePanelNotTaken,
        280.,
    ),
    (
        "temet-problemlist--default",
        Story::ProblemListDefault,
        200.,
    ),
    (
        "temet-issueactions--in-pane",
        Story::IssueActionsInPane,
        200.,
    ),
    ("temet-issuecard--default", Story::IssueCardDefault, 240.),
    ("temet-issuecard--quiet", Story::IssueCardQuiet, 240.),
    ("temet-issuecard--selected", Story::IssueCardSelected, 240.),
    ("temet-issuecard--with-menu", Story::IssueCardWithMenu, 240.),
    ("temet-stageboard--default", Story::StageBoardDefault, 900.),
    ("temet-agentrow--full", Story::AgentRowFull, 200.),
    ("temet-agentrow--narrow", Story::AgentRowNarrow, 200.),
    (
        "temet-stagesquare--all-stages",
        Story::StageSquareAllStages,
        400.,
    ),
    ("temet-stagesquare--moving", Story::StageSquareMoving, 200.),
    (
        "temet-statemark--all-states",
        Story::StateMarkAllStates,
        100.,
    ),
];

/// The stages the StageSquare shots draw: the daemon's nine, then the workflow's named ones.
const SQUARE_STAGES: [&str; 15] = [
    "new",
    "refining",
    "ready",
    "working",
    "fixing",
    "in review",
    "with arbiter",
    "merging",
    "done",
    "plan",
    "plan-review",
    "implement",
    "review",
    "merge",
    "install",
];

/// A caption beside a row of marks.
fn caption(text: &str, cx: &App) -> AnyElement {
    div()
        .w(px(130.))
        .flex_none()
        .text_size(theme::text::small(cx))
        .text_color(theme::colour::muted(cx))
        .child(text.to_string())
        .into_any_element()
}

/// Each stage's square in its five looks at 11 and 18 px, and the sent-back arrow.
fn stage_square_rows(cx: &App) -> AnyElement {
    let looks = [
        ("done", SquareLook::Done),
        ("needs", SquareLook::Needs { sent_back: false }),
        ("at work", SquareLook::AtWork { idle: false }),
        ("next", SquareLook::Next(2)),
        ("waiting", SquareLook::Waiting(3)),
    ];
    let gap = theme::space::s3(cx);
    let mut rows: Vec<AnyElement> = SQUARE_STAGES
        .iter()
        .map(|stage| {
            let squares = [SquareSize::Row, SquareSize::Stage]
                .into_iter()
                .flat_map(|size| {
                    looks.iter().map(move |(word, look)| {
                        StageSquare::new(format!("{stage}-{word}-{size:?}"), *stage, size, *look)
                    })
                });
            div()
                .flex()
                .items_center()
                .gap(gap)
                .child(caption(stage, cx))
                .children(squares)
                .into_any_element()
        })
        .collect();
    rows.push(
        div()
            .flex()
            .items_center()
            .gap(gap)
            .child(caption("sent back", cx))
            .children([SquareSize::Row, SquareSize::Stage].map(|size| {
                StageSquare::new(
                    format!("sent-back-{size:?}"),
                    "fixing",
                    size,
                    SquareLook::Needs { sent_back: true },
                )
            }))
            .into_any_element(),
    );
    div()
        .flex()
        .flex_col()
        .gap(theme::space::s2(cx))
        .children(rows)
        .into_any_element()
}

/// Each moving mark at 0, 25, 50 and 75% of its cycle, at 18 and 11 px.
fn moving_mark_rows(cx: &App) -> AnyElement {
    let marks = [
        ("lines", "refining"),
        ("blocks", "working"),
        ("read", "in review"),
        ("join", "merging"),
        ("fall", "install"),
        ("sweep", "deploy"),
    ];
    let gap = theme::space::s3(cx);
    let rows = marks.iter().map(|(mark, stage)| {
        let squares = [SquareSize::Stage, SquareSize::Row]
            .into_iter()
            .flat_map(|size| {
                [0., 0.25, 0.5, 0.75].map(|phase| {
                    StageSquare::new(
                        format!("{mark}-{size:?}-{phase}"),
                        *stage,
                        size,
                        SquareLook::AtWork { idle: false },
                    )
                    .at_phase(phase)
                })
            });
        div()
            .flex()
            .items_center()
            .gap(gap)
            .child(caption(&format!("{mark} ({stage})"), cx))
            .children(squares)
            .into_any_element()
    });
    div()
        .flex()
        .flex_col()
        .gap(theme::space::s2(cx))
        .children(rows)
        .into_any_element()
}

/// Each agent state's mark, then a working agent at each stage.
fn state_mark_rows(cx: &App) -> AnyElement {
    let gap = theme::space::s3(cx);
    let row = |label: &str, marks: Vec<StateMark>| {
        div()
            .flex()
            .items_center()
            .gap(gap)
            .child(caption(label, cx))
            .children(marks)
            .into_any_element()
    };
    let states: Vec<StateMark> = AgentState::ALL
        .iter()
        .map(|state| {
            StateMark::new(format!("state-{}", state.word()), *state).since(Some("14:02".into()))
        })
        .collect();
    let working: Vec<StateMark> = Stage::ALL
        .iter()
        .map(|stage| {
            StateMark::new(format!("working-{}", stage.name()), AgentState::Working)
                .stage(Some(*stage))
        })
        .collect();
    div()
        .flex()
        .flex_col()
        .gap(theme::space::s2(cx))
        .child(row("states", states))
        .child(row("working, by stage", working))
        .into_any_element()
}

/// An agent on a card, running.
fn running(id: &str) -> IssueCardAgent {
    IssueCardAgent {
        flow_stage: None,
        id: id.to_string().into(),
        label: id.to_string().into(),
        status: Status::Running,
        since_at: Some("14:02".into()),
        stage: Some(Stage::Working),
        stopped: false,
    }
}

/// The IssueCard shots' card: clacks#212 with two agents.
fn story_card() -> IssueCard {
    IssueCard::new(
        "clacks#212",
        "Relays drop the GNU overhead when a message passes through more than three towers",
    )
    .updated(Some("6 min ago".into()))
    .agents(vec![running("author-71"), running("investigator-6")])
    .on_open(|_, _| {})
    .movable(true)
    .on_agent_drop(|_, _, _| {})
}

/// An issue of the StageBoard shots.
fn board_issue(
    key: &str,
    title: &str,
    stage: Stage,
    updated: &str,
    agent: Option<&str>,
) -> BoardIssue {
    BoardIssue {
        key: key.to_string().into(),
        title: title.to_string().into(),
        stage,
        column: stage.name().into(),
        agents: agent.map(running).into_iter().collect(),
        decisions: 0,
        updated: Some(updated.to_string().into()),
        moves: None,
        assignable: None,
    }
}

/// The StageBoard shots' lanes: 0.4 and 0.5 open, Backlog closed.
fn board_lanes() -> Vec<BoardLane> {
    use Stage::*;
    let lane = |id: &str, note: Option<&str>, open: bool, issues: Vec<BoardIssue>| BoardLane {
        id: id.to_string().into(),
        title: id.to_string().into(),
        note: note.map(|n| n.to_string().into()),
        default_open: open,
        issues,
    };
    vec![
        lane(
            "0.4",
            None,
            true,
            vec![
                board_issue(
                    "clacks#212",
                    "Relays drop the GNU overhead when a message passes through more than three towers",
                    Fixing,
                    "6 min ago",
                    Some("author-71"),
                ),
                board_issue(
                    "clacks#215",
                    "Tower status page shows a relay as up for a minute after its shutters jam",
                    Working,
                    "14 min ago",
                    Some("author-69"),
                ),
                board_issue(
                    "clacks#219",
                    "Night lamps switch on by the clock instead of the light reading at each tower",
                    Ready,
                    "2 h ago",
                    None,
                ),
                board_issue(
                    "clacks#224",
                    "Codebook import rejects a page with more than 64 codes",
                    New,
                    "9 h ago",
                    None,
                ),
            ],
        ),
        lane(
            "0.5",
            None,
            true,
            vec![
                board_issue(
                    "clacks#201",
                    "Messages queued during fog are sent in the wrong order when the fog lifts",
                    InReview,
                    "3 min ago",
                    Some("reviewer-74"),
                ),
                board_issue(
                    "clacks#207",
                    "Add a per-tower message rate so the Hub can route around a slow tower",
                    Ready,
                    "1 h ago",
                    None,
                ),
                board_issue(
                    "clacks#208",
                    "Shutter driver retries a failed frame forever and blocks the line behind it",
                    Ready,
                    "1 h ago",
                    None,
                ),
                board_issue(
                    "clacks#210",
                    "Message search times out on a tower log with more than a million lines",
                    Ready,
                    "3 h ago",
                    None,
                ),
                board_issue(
                    "clacks#209",
                    "Codebook editor shows the wrong code count after an import",
                    Ready,
                    "4 h ago",
                    None,
                ),
                board_issue(
                    "clacks#211",
                    "Tower status page sorts relays by name instead of along the line",
                    Ready,
                    "5 h ago",
                    None,
                ),
            ],
        ),
        lane(
            "Backlog",
            Some("no group takes it"),
            false,
            vec![
                board_issue(
                    "clacks#160",
                    "Show which operator sent a message in the relay log",
                    Ready,
                    "4 h ago",
                    None,
                ),
                board_issue(
                    "clacks#228",
                    "Translate the status page into \u{dc}berwaldean",
                    New,
                    "10 h ago",
                    None,
                ),
                board_issue(
                    "clacks#230",
                    "Pigeon fallback for lines that are down longer than a day",
                    New,
                    "11 h ago",
                    None,
                ),
            ],
        ),
    ]
}

fn st(text: &str) -> SharedString {
    SharedString::from(text.to_string())
}

/// IssuePane's issue, radar#44, with the data each shot keeps.
fn pane(story: Story) -> IssuePane {
    let check = |done_when: &str, proven_by: &str, status: Status| PlanCheck {
        done_when: st(done_when),
        proven_by: st(proven_by),
        status: Some(status),
        status_text: None,
    };
    let plan = IssuePlan {
        folder: Some(st("omit:~/work/radar-2")),
        merge: Some(st("squash after CI and one approval")),
        checks: vec![
            check(
                "Signing in stores a user token in the system keyring",
                "cargo nextest run -p radar-slack sign_in",
                Status::Passed,
            ),
            check(
                "The token is read back after radar restarts",
                "restart radar, open #general",
                Status::Running,
            ),
            check(
                "A revoked token sends the user back to sign-in",
                "cargo nextest run -p radar-slack revoked",
                Status::Waiting,
            ),
        ],
    };
    let pull = IssuePullRequest {
        number: 212,
        repo: None,
        merged: None,
        branch: Some(st("radar-44-keyring-token")),
        ci: Some(Status::Passed),
        ci_text: Some(st("CI passed in 3 m 12 s")),
        lines: Some((184, 37)),
        files: Some(6),
    };
    let option = |id: &str, label: &str| DecisionOption {
        id: st(id),
        label: st(label),
    };
    let decision = |id: &str,
                    by: &str,
                    at: &str,
                    took: &str,
                    weighed: &[&str],
                    why: &str,
                    options: Vec<DecisionOption>,
                    before: &str| IssueDecision {
        id: st(id),
        decision: Decision {
            question: None,
            took: st(took),
            by: st(by),
            issue: None,
            at: Some(st(at)),
            cost: None,
            weighed: weighed.iter().map(|w| st(w)).collect(),
            why: Some(st(why)),
            options,
            overturn_before: Some(st(before)),
            overturned: None,
            overturned_to: None,
            overturn_reason: None,
        },
        draft: None,
        pending: false,
        error: None,
    };
    let decisions = vec![
        decision(
            "d1",
            "author \u{b7} Claude",
            "10:41",
            "Store the token in the system keyring (Secret Service on Linux, Keychain on macOS)",
            &[
                "Keyring",
                "Encrypted file in ~/.config",
                "Ask on every start",
            ],
            "Survives restarts, needs no key of our own, and is where other desktop apps keep tokens.",
            vec![
                option("file", "Encrypted file in ~/.config"),
                option("ask", "Ask on every start"),
            ],
            "the pull request merges",
        ),
        decision(
            "d2",
            "arbiter \u{b7} Claude",
            "10:52",
            "Refuse to store when the keyring is locked, rather than fall back to a file",
            &["Refuse and ask", "Fall back to a file"],
            "A plain-text fallback is the thing round 1 blocked.",
            vec![option("file", "Fall back to a file")],
            "round 2 closes",
        ),
    ];
    let base = IssuePane::new(
        "radar#44",
        "Signing in from radar stores a user token that outlives a restart",
    )
    .on_overturn(|_, _, _, _| {})
    .on_close(|_, _| {});
    match story {
        Story::IssuePaneFactsOnly => {
            IssuePane::new("radar#47", "Show unread counts per channel in the side bar")
                .on_overturn(|_, _, _, _| {})
                .on_close(|_, _| {})
        }
        _ => {
            let decisions = if story == Story::IssuePaneNoDecisions {
                Vec::new()
            } else {
                decisions
            };
            base.plan(Some(plan))
                .pull(Some(pull))
                .decisions(Some(decisions))
        }
    }
}

/// IssuePane's In The Shell shot: the work composites in AppShell, with the window's Needs you
/// listing the issues' decisions.
fn in_the_shell(cx: &App) -> AnyElement {
    let _ = cx;
    let agent = |id: &str, model: &str, status| GroupListAgent {
        model: Some(st(model)),
        ..GroupListAgent::new(id, status)
    };
    let nav = div()
        .child(GroupList::new(vec![GroupListGroup {
            id: st("sign-in"),
            name: st("radar sign-in"),
            note: Some(st("radar 0.4")),
            agents: vec![
                agent("author-1", "sonnet", Status::Running),
                agent("reviewer-2", "gpt-5-codex", Status::Waiting),
                agent("arbiter-3", "opus", Status::Idle),
            ],
            empty: None,
            more: None,
        }]))
        .child(MeterList::new(
            "Machines",
            vec![
                MeterListItem {
                    id: st("omit"),
                    label: st("omit"),
                    value: 0.75,
                    reading: st("3 / 4 slots"),
                    note: None,
                },
                MeterListItem {
                    id: st("deus"),
                    label: st("deus"),
                    value: 0.5,
                    reading: st("1 / 2 slots"),
                    note: None,
                },
            ],
        ));
    let need = |id: &str, issue: &str, took: &str, cost| IssueDecision {
        id: st(id),
        decision: Decision {
            question: None,
            took: st(took),
            by: st("arbiter \u{b7} Claude"),
            issue: Some(st(issue)),
            at: None,
            cost: Some(cost),
            weighed: Vec::new(),
            why: None,
            options: Vec::new(),
            overturn_before: Some(st("merge")),
            overturned: None,
            overturned_to: None,
            overturn_reason: None,
        },
        draft: None,
        pending: false,
        error: None,
    };
    let issue = |key: &str, title: &str, stage, agent: &str, updated: &str| IssueSummary {
        squares: Vec::new(),
        failed: None,
        key: st(key),
        title: st(title),
        stage,
        group: None,
        milestone: None,
        agents: vec![running(agent)],
        updated: st(updated),
        decisions: 0,
        status: temet_work_app::list_state::IssueStatus::Busy,
    };
    AppShell::new(nav)
        .side_fit(pane(Story::IssuePaneDecisions))
        .child(NeedsYou::new(vec![
            need(
                "n1",
                "radar#51",
                "Slack channel list pages past 1,000 channels",
                UndoCost::High,
            ),
            need(
                "n2",
                "radar#44",
                "Signing in from radar stores a user token that outlives a restart",
                UndoCost::Medium,
            ),
        ]))
        .child(
            MilestonePanel::new("radar 0.4")
                .done(7)
                .total(12)
                .due("12 Dec")
                .child(
                    IssueTable::new(
                        "shell-issues",
                        vec![
                            issue(
                                "radar#44",
                                "Signing in from radar stores a user token that outlives a restart",
                                Stage::InReview,
                                "reviewer \u{b7} Codex",
                                "4 min ago",
                            ),
                            issue(
                                "radar#51",
                                "Slack channel list pages past 1,000 channels",
                                Stage::WithArbiter,
                                "arbiter \u{b7} Claude",
                                "11 min ago",
                            ),
                            issue(
                                "radar#47",
                                "Show unread counts per channel in the side bar",
                                Stage::Refining,
                                "refiner \u{b7} Claude",
                                "20 min ago",
                            ),
                        ],
                    )
                    .selected(Some(st("radar#44")))
                    .on_select(|_, _, _| {}),
                ),
        )
        .into_any_element()
}

/// The MilestonePanel shots' issues, radar 0.4's, in a table.
fn radar_issues(id: &'static str) -> IssueTable {
    let issue = |key: &str, title: &str, stage, agent: &str, updated: &str| IssueSummary {
        squares: Vec::new(),
        failed: None,
        key: st(key),
        title: st(title),
        stage,
        group: None,
        milestone: None,
        agents: vec![running(agent)],
        updated: st(updated),
        decisions: 0,
        status: temet_work_app::list_state::IssueStatus::Busy,
    };
    IssueTable::new(
        id,
        vec![
            issue(
                "radar#44",
                "Signing in from radar stores a user token that outlives a restart",
                Stage::InReview,
                "reviewer \u{b7} Codex",
                "4 min ago",
            ),
            issue(
                "radar#51",
                "Slack channel list pages past 1,000 channels",
                Stage::WithArbiter,
                "arbiter \u{b7} Claude",
                "11 min ago",
            ),
            issue(
                "radar#42",
                "Keep the cursor row when a message arrives",
                Stage::InReview,
                "reviewer \u{b7} Codex",
                "26 min ago",
            ),
        ],
    )
    .selected(Some(st("radar#44")))
    .on_select(|_, _, _| {})
}

/// The IssueTable shot grouped by stage with the Milestone column.
fn by_stage_with_milestone() -> IssueTable {
    let issue = |key: &str, title: &str, stage, milestone: &str, updated: &str| IssueSummary {
        squares: Vec::new(),
        failed: None,
        key: st(key),
        title: st(title),
        stage,
        group: None,
        milestone: Some(st(milestone)),
        agents: Vec::new(),
        updated: st(updated),
        decisions: 0,
        status: temet_work_app::list_state::IssueStatus::Busy,
    };
    IssueTable::new(
        "by-stage",
        vec![
            issue(
                "clacks#212",
                "Relays drop the GNU overhead when a message passes through more than three towers",
                Stage::Fixing,
                "0.4",
                "6 min ago",
            ),
            issue(
                "clacks#201",
                "Messages queued during fog are sent in the wrong order when the fog lifts",
                Stage::InReview,
                "0.5",
                "3 min ago",
            ),
            issue(
                "clacks#215",
                "Tower status page shows a relay as up for a minute after its shutters jam",
                Stage::Working,
                "0.4",
                "14 min ago",
            ),
            issue(
                "clacks#160",
                "Show which operator sent a message in the relay log",
                Stage::Ready,
                "Backlog",
                "4 h ago",
            ),
            issue(
                "clacks#228",
                "Translate the status page into \u{dc}berwaldean",
                Stage::New,
                "Backlog",
                "10 h ago",
            ),
        ],
    )
    .group_by(GroupBy::Stage)
    .show_milestone(true)
    .show_agent(false)
    .selected(Some(st("radar#44")))
    .on_select(|_, _, _| {})
}

/// An agent of the SideNav shots: its name, what it is on, its state and how long it has
/// been in it.
fn nav_agent(name: &str, on: &str, status: Status, since: &str) -> SideNavAgent {
    SideNavAgent {
        on: Some(st(on)),
        since: Some(st(since)),
        ..SideNavAgent::new(name.to_string(), status)
    }
}

/// A SideNav shot's project with its groups and how many things wait on the person.
fn nav_project(id: &str, waiting: usize, groups: Vec<SideNavGroup>) -> SideNavProject {
    SideNavProject {
        waiting,
        paused: false,
        groups,
        ..SideNavProject::new(id.to_string())
    }
}

/// The SideNav shots' two areas: radar and mike with their groups and agents, two projects
/// with none, and the three guild projects.
fn nav_areas() -> Vec<SideNavArea> {
    let group = |id: &str, name: &str, note: &str, agents| SideNavGroup {
        id: st(id),
        name: st(name),
        note: Some(st(note)),
        agents,
    };
    vec![
        SideNavArea {
            id: st("temet"),
            name: st("temet"),
            projects: vec![
                nav_project(
                    "radar",
                    2,
                    vec![
                        group(
                            "sign-in",
                            "sign-in",
                            "radar 0.4",
                            vec![
                                nav_agent("refiner-12", "radar#47", Status::Idle, "2m"),
                                nav_agent("author-71", "radar#44", Status::Running, "14m"),
                                nav_agent("reviewer-9", "radar#44", Status::Waiting, "3m"),
                                nav_agent("investigator-4", "radar#41", Status::Blocked, "1h"),
                            ],
                        ),
                        group("unread", "unread counts", "radar 0.5", Vec::new()),
                    ],
                ),
                nav_project(
                    "mike",
                    1,
                    vec![group(
                        "fleet",
                        "fleet",
                        "mike 1.2",
                        vec![
                            nav_agent("author-3", "mike#310", Status::Running, "<1m"),
                            nav_agent("reviewer-8", "mike#305", Status::Passed, "6m"),
                        ],
                    )],
                ),
                nav_project("ask-kit", 0, Vec::new()),
                nav_project("tether", 0, Vec::new()),
            ],
        },
        SideNavArea {
            id: st("guild"),
            name: st("guild"),
            projects: vec![
                nav_project("guild-ui", 3, Vec::new()),
                nav_project("guild-api", 0, Vec::new()),
                nav_project("guild-base", 0, Vec::new()),
            ],
        },
    ]
}

/// The SideNav shots, with their args.
fn side_nav(story: Story) -> SideNav {
    let named = |names: &[&str]| -> Vec<SideNavProject> {
        names
            .iter()
            .map(|n| SideNavProject::new(n.to_string()))
            .collect()
    };
    let nav = match story {
        Story::SideNavProjects => SideNav::new(nav_areas())
            .projects(named(&["dotfiles"]))
            .selected("radar")
            .selected_agent("author-71"),
        Story::SideNavFoldedProject => SideNav::new(nav_areas())
            .selected("radar")
            .default_closed([st("radar")]),
        Story::SideNavFoldedArea => SideNav::new(nav_areas())
            .selected("mike")
            .default_closed([st("guild")]),
        Story::SideNavNoAreas => SideNav::new(Vec::new())
            .projects(vec![
                nav_project("clacks", 4, Vec::new()),
                nav_project("watch-rota", 0, Vec::new()),
            ])
            .selected("clacks"),
        Story::SideNavColours => SideNav::new(Vec::new())
            .projects(named(&[
                "clacks",
                "semaphore-hub",
                "tower-rota",
                "watch-rota",
                "grand-trunk",
            ]))
            .selected("clacks"),
        _ => SideNav::new(nav_areas())
            .projects(named(&["dotfiles"]))
            .selected("radar")
            .collapsed(true),
    };
    let nav = nav.on_select(|_, _, _| {});
    if story == Story::SideNavColours {
        nav.product("temet-work")
    } else if story == Story::SideNavRail {
        nav.on_collapsed_change(|_, _, _| {})
    } else {
        nav.product("temet-work").on_collapsed_change(|_, _, _| {})
    }
}

/// A check as the CheckList shots draw one.
fn check(done_when: &str, proven_by: &str, status: Option<Status>) -> PlanCheck {
    PlanCheck {
        done_when: done_when.to_string().into(),
        proven_by: proven_by.to_string().into(),
        status,
        status_text: None,
    }
}

/// The checks of a CheckList shot.
fn checks(story: Story) -> Vec<PlanCheck> {
    let sign_in = || {
        check(
            "Signing in stores a user token in the system keyring",
            "cargo nextest run -p radar-slack sign_in",
            Some(Status::Passed),
        )
    };
    let revoked = |status| {
        check(
            "A revoked token sends the user back to sign-in",
            "cargo nextest run -p radar-slack revoked",
            Some(status),
        )
    };
    match story {
        Story::CheckListDefault => vec![
            sign_in(),
            check(
                "The token is read back after radar restarts",
                "restart radar, open #general",
                Some(Status::Running),
            ),
            revoked(Status::Waiting),
        ],
        Story::CheckListFailedAndTimed => vec![
            PlanCheck {
                status_text: Some("Passed in 41 s".into()),
                ..sign_in()
            },
            revoked(Status::Failed),
        ],
        Story::CheckListNotRunYet => vec![
            check(
                "Night lamps switch on when the tower's own light sensor reads below the level \
                 its operator set.",
                "cargo nextest run -p clacks-lamps sensor_switches_on",
                None,
            ),
            check(
                "A failed sensor leaves the lamps on the clock, never on all day or off all \
                 night.",
                "cargo nextest run -p clacks-lamps failed_sensor_uses_clock",
                None,
            ),
        ],
        Story::CheckListLongChecks => vec![
            check(
                "A message sent from Ankh-Morpork to Genua over the eight towers of the coast \
                 line arrives with the X-Clacks-Overhead field exactly as the sending tower set \
                 it: the same value, in the same position in the header, with no extra spaces \
                 and no second copy of the field. This holds when the message is rerouted by \
                 the Hub after it has left the first tower, when it waits at any tower during \
                 fog and is sent on later, and when a tower on the way restarts while the \
                 message is in its queue.",
                "cargo nextest run -p clacks-network overhead_survives_eight_towers \
                 overhead_survives_reroute overhead_survives_fog overhead_survives_restart \
                 overhead_survives_signal_box",
                Some(Status::Passed),
            ),
            check(
                "The relay's log line for a hop shows the overhead at debug level and is absent \
                 at info. At info a tower's log grows by no more lines per message than it did \
                 before the change, measured over an hour of the recorded Ankh-Morpork traffic \
                 replayed through a test tower.",
                "scripts/replay-traffic --line ankh-morpork --hours 1 --level info, then compare \
                 line counts with the run on main; the counts must match to the line",
                Some(Status::Waiting),
            ),
            check(
                "No setting turns the copy off on any tower.",
                "grep for overhead in the tower config schema finds no key",
                Some(Status::Passed),
            ),
        ],
        _ => Vec::new(),
    }
}

/// The CutPanel shots' padded content: `<strong>radar 0.4</strong>` over a muted line.
fn milestone(cx: &App) -> AnyElement {
    div()
        .child(
            div()
                .font_weight(theme::text::bold_weight(cx))
                .child("radar 0.4"),
        )
        .child(
            div()
                .text_color(theme::colour::muted(cx))
                .child("7 / 12 done \u{b7} due 12 Dec"),
        )
        .into_any_element()
}

/// One shot's part on the page ground, inset.
struct Gallery {
    story: Story,
}

impl Render for Gallery {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use theme::{colour, space, text};
        let gap = space::s4(cx);
        let row = || div().flex().flex_wrap().gap(gap);
        let panel = |attention: bool, here: bool, cx: &App| {
            CutPanel::new()
                .padded(true)
                .attention(attention)
                .here(here)
                .child(milestone(cx))
        };
        let part: AnyElement = match self.story {
            Story::StageTagAllStages => row()
                .children(Stage::ALL.map(StageTag::new))
                .into_any_element(),
            Story::StageTagWithRound => row()
                .child(StageTag::new(Stage::InReview).round(Some(2)))
                .child(StageTag::new(Stage::Fixing).round(Some(1)))
                .child(StageTag::new(Stage::WithArbiter).round(Some(3)))
                .into_any_element(),
            Story::TagIntents => row()
                .child(Tag::new("Keyring"))
                .child(Tag::new("radar 0.4").intent(Intent::Primary))
                .child(Tag::new("+184").intent(Intent::Success))
                .child(
                    Tag::new("high to undo")
                        .intent(Intent::Warning)
                        .icon(IconName::WarningSign),
                )
                .child(Tag::new("\u{2212}37").intent(Intent::Danger))
                .into_any_element(),
            Story::CheckListDefault
            | Story::CheckListFailedAndTimed
            | Story::CheckListNoChecks
            | Story::CheckListNotRunYet
            | Story::CheckListLongChecks => div()
                .max_w(theme::size::col_right(cx, window.viewport_size().width))
                .child(CheckList::new("story", checks(self.story)))
                .into_any_element(),
            Story::Form(form) => form_part(form, window, cx),
            Story::CutPanelPadded => panel(false, false, cx).into_any_element(),
            Story::CutPanelAttention => panel(true, false, cx).into_any_element(),
            Story::CutPanelHere => panel(false, true, cx).into_any_element(),
            Story::CutPanelHereWithAttention => panel(true, true, cx).into_any_element(),
            Story::CutPanelMachinesWithOneHere => div()
                .flex()
                .flex_col()
                .children(
                    [
                        ("omit", Status::Running, false),
                        ("mac", Status::Running, true),
                        ("deus", Status::Idle, false),
                    ]
                    .map(|(name, status, here)| {
                        CutPanel::new().padded(true).here(here).child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(space::s2(cx))
                                .child(div().font_weight(text::bold_weight(cx)).child(name))
                                .child(StatusTag::new(status)),
                        )
                    }),
                )
                .into_any_element(),
            Story::IssuePaneDecisions
            | Story::IssuePanePlan
            | Story::IssuePanePullRequest
            | Story::IssuePaneFactsOnly
            | Story::IssuePaneNoDecisions => div()
                .max_w(theme::size::col_right(cx, window.viewport_size().width))
                .child(pane(self.story))
                .into_any_element(),
            Story::IssuePaneInTheShell => return in_the_shell(cx),
            Story::SideNavProjects
            | Story::SideNavFoldedProject
            | Story::SideNavFoldedArea
            | Story::SideNavNoAreas
            | Story::SideNavColours => div()
                .w(theme::size::col_left(cx, window.viewport_size().width))
                .p(space::s4(cx))
                .bg(colour::panel(cx))
                .child(side_nav(self.story))
                .into_any_element(),
            Story::SideNavRail => div()
                .w(theme::size::col_rail(cx))
                .py(space::s4(cx))
                .bg(colour::panel(cx))
                .child(side_nav(self.story))
                .into_any_element(),
            Story::IssueTableByStageWithMilestone => CutPanel::new()
                .child(by_stage_with_milestone())
                .into_any_element(),
            Story::MilestonePanelNotTaken => MilestonePanel::new("Backlog")
                .done(1)
                .total(44)
                .note(Some(st("no group takes it")))
                .child(radar_issues("not-taken"))
                .into_any_element(),
            Story::IssueActionsInPane => div()
                .flex()
                .child(
                    IssueActions::new(Stage::Ready)
                        .on_refine(|_, _| {})
                        .move_to(vec!["new".into()])
                        .on_move(|_, _, _| {})
                        .assignable(vec![IssueActionsAgent {
                            id: "refiner-82".into(),
                            label: "refiner-82".into(),
                            detail: Some("clacks#215".into()),
                        }])
                        .on_assign(|_, _, _| {})
                        .assigned(vec![IssueActionsAgent {
                            id: "author-71".into(),
                            label: "author-71".into(),
                            detail: Some("clacks#219".into()),
                        }])
                        .on_unassign(|_, _, _| {}),
                )
                .into_any_element(),
            Story::IssueCardDefault => story_card().into_any_element(),
            Story::IssueCardSelected => story_card().selected(true).into_any_element(),
            Story::IssueCardQuiet => IssueCard::new(
                "clacks#228",
                "Translate the status page into \u{dc}berwaldean",
            )
            .updated(Some("10 h ago".into()))
            .on_open(|_, _| {})
            .movable(true)
            .on_agent_drop(|_, _, _| {})
            .into_any_element(),
            Story::IssueCardWithMenu => story_card()
                .menu(|_, _, _| {
                    IssueActions::new(Stage::Fixing)
                        .on_refine(|_, _| {})
                        .on_move(|_, _, _| {})
                        .assignable(vec![IssueActionsAgent {
                            id: "refiner-82".into(),
                            label: "refiner-82".into(),
                            detail: Some("free".into()),
                        }])
                        .on_assign(|_, _, _| {})
                        .assigned(vec![IssueActionsAgent {
                            id: "author-71".into(),
                            label: "author-71".into(),
                            detail: Some("clacks#212".into()),
                        }])
                        .on_unassign(|_, _, _| {})
                        .into_any_element()
                })
                .into_any_element(),
            Story::StageSquareAllStages => stage_square_rows(cx),
            Story::StageSquareMoving => moving_mark_rows(cx),
            Story::StateMarkAllStates => state_mark_rows(cx),
            Story::AgentRowFull | Story::AgentRowNarrow => {
                div().children(agent_rows()).into_any_element()
            }
            Story::StageBoardDefault => StageBoard::new("story", board_lanes())
                .selected(Some("clacks#212".into()))
                .on_open(|_, _, _| {})
                .on_move(|_, _, _, _| {})
                .on_assign(|_, _, _, _| {})
                .into_any_element(),
            Story::ProblemListDefault => div()
                .max_w(px(720.))
                .child(ProblemList::new(vec![
                    ListProblem {
                        name: st("tracker"),
                        text: st("GitHub answered 502 three times; the next read is in 2 min"),
                        scope: ProblemScope::Machine,
                        target: None,
                        report: 1,
                    },
                    ListProblem {
                        name: st("start reviewer on clacks#203"),
                        text: st(
                            "the runner could not open a terminal: no free slot on local; it \
                             tries again when one frees",
                        ),
                        scope: ProblemScope::Project(st("clacks")),
                        target: None,
                        report: 2,
                    },
                ]))
                .into_any_element(),
        };
        let part = match self.story {
            Story::IssueCardDefault
            | Story::IssueCardQuiet
            | Story::IssueCardSelected
            | Story::IssueCardWithMenu => div()
                .w(theme::size::board_col_min(cx))
                .child(part)
                .into_any_element(),
            _ => part,
        };
        let framed = match self.story {
            Story::CutPanelPadded
            | Story::CutPanelAttention
            | Story::CutPanelHere
            | Story::CutPanelHereWithAttention
            | Story::CutPanelMachinesWithOneHere => div().max_w(px(520.)).child(part),
            Story::AgentRowNarrow => div().w(px(760.)).child(part),
            _ => div().child(part),
        };
        div()
            .size_full()
            .bg(colour::page(cx))
            .text_color(colour::text(cx))
            .text_size(text::body(cx))
            .font_family(text::family(cx))
            .line_height(text::line_height(cx))
            .p(space::s6(cx))
            .child(framed)
            .into_any_element()
    }
}

/// AgentRow's dense rows, as the view fixture's agents read: at work in a shared folder, failed
/// with a cost, blocked with no known window, and stopped by the person with no reading.
fn agent_rows() -> Vec<AgentRow> {
    let since_start = |idle_at: usize, then: Minute| {
        let mut series = vec![None; idle_at];
        series.push(Some(Minute::Idle));
        series.resize(30, Some(then));
        series
    };
    let yard = || {
        Some(SharedFolder {
            folder: st("yard-1"),
            agents: 2,
        })
    };
    vec![
        AgentRow::dense("author-2", "author-2", Status::Running)
            .on(Some(st("watch#3")))
            .model(Some(st("anthill")))
            .since(Some(st("2m")))
            .activity(Some(st(
                "winding the clock and checking each gear against the escapement drawing",
            )))
            .context(Some(ContextFill {
                tokens: 84_000,
                window: Some(200_000),
            }))
            .usage(Some(Used {
                tokens: 1_250_000,
                cost_cents: None,
            }))
            .series(since_start(12, Minute::Working))
            .shared(yard()),
        AgentRow::dense("author-4", "author-4", Status::Failed)
            .on(Some(st("watch#5")))
            .model(Some(st("anthill")))
            .since(Some(st("12m")))
            .activity(Some(st("usage limit reached")))
            .context(Some(ContextFill {
                tokens: 176_000,
                window: Some(258_400),
            }))
            .usage(Some(Used {
                tokens: 2_900_000,
                cost_cents: Some(1234),
            }))
            .series(since_start(16, Minute::Errored))
            .shared(yard()),
        AgentRow::dense("reviewer-3", "reviewer-3", Status::Blocked)
            .on(Some(st("watch#4")))
            .model(Some(st("anthill")))
            .since(Some(st("14m")))
            .activity(Some(st("permission")))
            .context(Some(ContextFill {
                tokens: 20_500,
                window: None,
            }))
            .usage(Some(Used {
                tokens: 41_000,
                cost_cents: None,
            }))
            .series(since_start(14, Minute::Blocked)),
        AgentRow::dense("refiner-1", "refiner-1", Status::Idle)
            .on(Some(st("watch#2")))
            .since(Some(st("19m")))
            .series(since_start(10, Minute::Idle))
            .stopped(true),
    ]
}

fn anyhow_exit(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2)
}

/// Writes 8-bit RGBA pixels as a PNG, with the image data in stored (uncompressed) deflate
/// blocks, so the tool needs no image library of its own.
fn write_png(path: &str, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    let row = width as usize * 4;
    let mut raw = Vec::with_capacity((row + 1) * height as usize);
    for line in rgba.chunks(row) {
        raw.push(0);
        raw.extend_from_slice(line);
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(65_535).collect();
    for (i, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(i + 1 == blocks.len()));
        let len = block.len() as u16;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&(!len).to_le_bytes());
        zlib.extend_from_slice(block);
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut header = Vec::new();
    header.extend_from_slice(&width.to_be_bytes());
    header.extend_from_slice(&height.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);

    let mut out = std::fs::File::create(path)?;
    out.write_all(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a])?;
    for (kind, data) in [(b"IHDR", &header), (b"IDAT", &zlib), (b"IEND", &Vec::new())] {
        out.write_all(&(data.len() as u32).to_be_bytes())?;
        let mut chunk = kind.to_vec();
        chunk.extend_from_slice(data);
        out.write_all(&chunk)?;
        out.write_all(&crc32(&chunk).to_be_bytes())?;
    }
    Ok(())
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// A form part shot: the text fields, radios and dialogs, and the parts built from
/// them.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    TextAreaAutoResize,
    InputGroupLabelled,
    InputGroupSmall,
    InputGroupDisabled,
    RadioGroupOptions,
    RadioGroupInline,
    RadioGroupDisabled,
    RefineDialogDefault,
    RefineDialogNoPlan,
    DecisionShort,
    DecisionOverturnReady,
    DecisionNoOptions,
    DecisionWithQuestion,
    DecisionWithQuestionOverturning,
    DecisionOneOtherOption,
    DecisionSending,
    DecisionNotSent,
    DecisionSent,
}

/// Each form part shot: its id, the part, and the frame's height.
const FORM_PARTS: &[(&str, Story, f32)] = &[
    (
        "blueprint-textarea--auto-resize",
        Story::Form(Form::TextAreaAutoResize),
        300.,
    ),
    (
        "temet-inputgroup--labelled",
        Story::Form(Form::InputGroupLabelled),
        300.,
    ),
    (
        "temet-inputgroup--small",
        Story::Form(Form::InputGroupSmall),
        300.,
    ),
    (
        "temet-inputgroup--disabled",
        Story::Form(Form::InputGroupDisabled),
        300.,
    ),
    (
        "blueprint-radiogroup--options",
        Story::Form(Form::RadioGroupOptions),
        300.,
    ),
    (
        "blueprint-radiogroup--inline",
        Story::Form(Form::RadioGroupInline),
        300.,
    ),
    (
        "blueprint-radiogroup--disabled",
        Story::Form(Form::RadioGroupDisabled),
        300.,
    ),
    (
        "temet-refinedialog--default",
        Story::Form(Form::RefineDialogDefault),
        560.,
    ),
    (
        "temet-refinedialog--no-plan",
        Story::Form(Form::RefineDialogNoPlan),
        560.,
    ),
    (
        "temet-decisionrow--short",
        Story::Form(Form::DecisionShort),
        420.,
    ),
    (
        "temet-decisionrow--overturn-ready",
        Story::Form(Form::DecisionOverturnReady),
        420.,
    ),
    (
        "temet-decisionrow--no-options",
        Story::Form(Form::DecisionNoOptions),
        420.,
    ),
    (
        "temet-decisionrow--with-question",
        Story::Form(Form::DecisionWithQuestion),
        420.,
    ),
    (
        "temet-decisionrow--with-question-overturning",
        Story::Form(Form::DecisionWithQuestionOverturning),
        420.,
    ),
    (
        "temet-decisionrow--one-other-option",
        Story::Form(Form::DecisionOneOtherOption),
        420.,
    ),
    (
        "temet-decisionrow--sending",
        Story::Form(Form::DecisionSending),
        420.,
    ),
    (
        "temet-decisionrow--not-sent",
        Story::Form(Form::DecisionNotSent),
        520.,
    ),
    (
        "temet-decisionrow--sent",
        Story::Form(Form::DecisionSent),
        420.,
    ),
];

/// A check as the RefineDialog shots draw one.
fn refine_check(done_when: &str, proven_by: &str) -> RefineCheck {
    RefineCheck {
        done_when: done_when.to_string().into(),
        proven_by: proven_by.to_string().into(),
    }
}

/// The DecisionRow shots' decision: a short one, or the one with the
/// agent's question.
fn decision(question: bool) -> Decision {
    let s = |text: &str| SharedString::from(text.to_string());
    let option = |id: &str, label: &str| DecisionOption {
        id: s(id),
        label: s(label),
    };
    if question {
        Decision {
            question: Some(s(
                "How many towers should the end-to-end test send a message through?",
            )),
            took: s("8"),
            by: s("refiner-66"),
            issue: None,
            at: None,
            cost: Some(UndoCost::Low),
            weighed: Vec::new(),
            why: Some(s(
                "Four is the smallest count that shows the bug, but the Ankh-Morpork to Genua line \
                 has eight towers and is the longest in use. Eight covers both without making the \
                 test slower than the rest of the suite; twelve added forty seconds and covered no \
                 line that exists.",
            )),
            options: vec![option("1", "4"), option("3", "12")],
            overturn_before: Some(s("merge")),
            overturned: None,
            overturned_to: None,
            overturn_reason: None,
        }
    } else {
        Decision {
            question: None,
            took: s("Page the channel list 200 at a time instead of loading all"),
            by: s("arbiter \u{b7} Claude"),
            issue: Some(s("radar#51")),
            at: None,
            cost: Some(UndoCost::High),
            weighed: Vec::new(),
            why: None,
            options: vec![
                option("all", "Load every channel at once"),
                option("page-1000", "Page the channel list 1,000 at a time"),
            ],
            overturn_before: Some(s("merge, in about 20 min")),
            overturned: None,
            overturned_to: None,
            overturn_reason: None,
        }
    }
}

/// The reason the DecisionRow shots with the question type.
const REASON: &str =
    "The \u{dc}berwald line has twelve towers from next month, so the test should cover it.";

/// A form shot's part, framed to its width.
fn form_part(form: Form, window: &mut Window, cx: &mut App) -> AnyElement {
    let col = theme::size::col_right(cx, window.viewport_size().width);
    let draft = |option: Option<&str>, reason: Option<&str>| {
        Some(OverturnDraft {
            option: option.map(|o| o.to_string().into()),
            reason: reason.map(|r| r.to_string().into()),
        })
    };
    let row = |d: Decision| DecisionRow::new("story", d).on_overturn(|_, _, _| {});
    let short = |row: DecisionRow| div().max_w(col * 2.).child(row).into_any_element();
    let asked = |row: DecisionRow| div().max_w(col).child(row).into_any_element();
    let radios = |names: &[&str]| names.iter().map(|n| Radio::new(*n, *n)).collect::<Vec<_>>();
    match form {
        Form::TextAreaAutoResize => div()
            .w(px(400.))
            .child(
                TextArea::new("story")
                    .fill(true)
                    .auto_resize(true)
                    .default_value(
                        "Reproduce: sign in, restart radar, open settings.\nThe token is still there.",
                    ),
            )
            .into_any_element(),
        Form::InputGroupLabelled => div()
            .max_w(px(320.))
            .child(
                FormGroup::new()
                    .label("Branch")
                    .child(InputGroup::new("story").default_value("radar-44-keyring-token")),
            )
            .into_any_element(),
        Form::InputGroupSmall => div()
            .max_w(px(320.))
            .child(
                InputGroup::new("story")
                    .size(InputSize::Small)
                    .left_icon(IconName::Search)
                    .default_value("omit"),
            )
            .into_any_element(),
        Form::InputGroupDisabled => div()
            .max_w(px(320.))
            .child(
                InputGroup::new("story")
                    .disabled(true)
                    .default_value("builder-2"),
            )
            .into_any_element(),
        Form::RadioGroupOptions => RadioGroup::new(
            "story",
            radios(&["refiner", "author", "reviewer", "arbiter"]),
        )
        .label("Role")
        .into_any_element(),
        Form::RadioGroupInline => RadioGroup::new("story", radios(&["omit", "deus", "mac"]))
            .label("Machine")
            .inline(true)
            .into_any_element(),
        Form::RadioGroupDisabled => {
            RadioGroup::new("story", radios(&["opus", "sonnet", "gpt-5-codex"]))
                .label("Model")
                .disabled(true)
                .into_any_element()
        }
        Form::RefineDialogDefault => RefineDialog::new(
            "story",
            "clacks#219",
            "Night lamps switch on by the clock instead of the light reading at each tower",
            vec![
                refine_check(
                    "Night lamps switch on when the tower's own light sensor reads below the level its operator set.",
                    "cargo nextest run -p clacks-lamps sensor_switches_on",
                ),
                refine_check(
                    "A failed sensor leaves the lamps on the clock, never on all day or off all night.",
                    "cargo nextest run -p clacks-lamps failed_sensor_uses_clock",
                ),
                refine_check(
                    "The six \u{dc}berwald towers with older controllers stay on the clock, and the plan says so.",
                    "docs/handbook/lamps.md, read in review",
                ),
            ],
        )
        .is_open(true)
        .into_any_element(),
        Form::RefineDialogNoPlan => RefineDialog::new(
            "story",
            "clacks#228",
            "Translate the status page into \u{dc}berwaldean",
            Vec::new(),
        )
        .is_open(true)
        .into_any_element(),
        Form::DecisionShort => short(row(decision(false))),
        Form::DecisionOverturnReady => short(row(decision(false)).default_draft(draft(
            Some("page-1000"),
            Some("200 at a time makes five requests where one would do."),
        ))),
        Form::DecisionNoOptions => short(row(Decision {
            options: Vec::new(),
            ..decision(false)
        })),
        Form::DecisionWithQuestion => asked(row(decision(true))),
        Form::DecisionWithQuestionOverturning => {
            asked(row(decision(true)).default_draft(draft(None, None)))
        }
        Form::DecisionOneOtherOption => asked(
            row(Decision {
                question: Some("Should the fix ship behind a setting so a tower can turn it off?".into()),
                took: "No setting".into(),
                cost: Some(UndoCost::Medium),
                why: Some(
                    "A setting would let one tower drop the overhead again, which is the bug.".into(),
                ),
                options: vec![DecisionOption {
                    id: "1".into(),
                    label: "Yes, on by default".into(),
                }],
                ..decision(true)
            })
            .default_draft(draft(None, None)),
        ),
        Form::DecisionSending => asked(
            row(decision(true))
                .default_draft(draft(Some("3"), Some(REASON)))
                .pending(true),
        ),
        Form::DecisionNotSent => asked(
            row(decision(true))
                .default_draft(draft(Some("3"), Some(REASON)))
                .error(Some(
                    "No temet-work daemon answers at ~/.local/state/temet-work/daemon.sock. Start \
                     the daemon, then press Overturn again."
                        .into(),
                )),
        ),
        Form::DecisionSent => asked(row(Decision {
            overturned: Some("Overturned just now".into()),
            overturned_to: Some("12".into()),
            overturn_reason: Some(REASON.into()),
            ..decision(true)
        })),
    }
}
