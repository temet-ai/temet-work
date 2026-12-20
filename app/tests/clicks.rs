//! Clicks and keys on the Project page and its parts, drawn under GPUI's test support with no
//! window, and the commands they send. Run with `cargo test --features shots --test clicks`.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AppContext, Entity, InteractiveElement, IntoElement, KeyUpEvent, Keystroke, Modifiers,
    ParentElement, ScrollDelta, ScrollEvent, Styled, TestAppContext, TestDispatcher,
    VisualTestContext, div, point, px,
};
use gpui_component::Root;
use temet_work_app::components::Intent;
use temet_work_app::components::controls::input_group::InputGroup;
use temet_work_app::components::labels::icon::IconName;
use temet_work_app::components::labels::stage_tag::Stage;
use temet_work_app::components::labels::state_mark::{AgentState, StateMark};
use temet_work_app::components::labels::status_tag::Status;
use temet_work_app::composites::board::stage_board::{BoardIssue, BoardLane, StageBoard};
use temet_work_app::composites::decisions::decision_row::{
    Decision, DecisionOption, DecisionRow, OverturnChoice, UndoCost,
};
use temet_work_app::composites::issues::check_list::{CheckList, PlanCheck};
use temet_work_app::composites::issues::issue_actions::{IssueActions, IssueActionsAgent};
use temet_work_app::composites::issues::issue_card::IssueCard;
use temet_work_app::composites::issues::issue_pane::IssuePane;
use temet_work_app::composites::issues::refine_dialog::{RefineCheck, RefineDialog, Sending};
use temet_work_app::composites::navigation::group_list::{
    GroupList, GroupListAgent, GroupListGroup,
};
use temet_work_app::composites::projects::add_project_dialog::{AddEvent, AddScreen};
use temet_work_app::daemon::{Problem, Run, STALE};
use temet_work_app::pages::project::{Grouping, Project, ViewMode};
use temet_work_app::{assets, sample, theme, view_map};
use temet_work_view::Command;
use temet_work_view::files::{AddAnswers, QUESTIONS, RepoSays};
use temet_work_view::follow::Followed;
use temet_work_view::ids::{AgentId, IssueId, ProjectId};
use temet_work_view::machine::MachineChange;
use temet_work_view::model::Check;
use temet_work_view::model::Step;
use temet_work_view::version::{Guard, Version};
use temet_work_view::view::StageWord;

/// The page in a test window, drawn.
fn page() -> (Entity<Project>, &'static mut VisualTestContext) {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
    });
    let page = cx.new(|_| Project::new(sample::project_view(), sample::selected()));
    let root = page.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    (page, vcx)
}

/// One frame, after the work the last click started.
fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

/// Scrolls the main column until the element drawn with `selector` is in the window: Needs you
/// lists every open decision above the issues.
fn reveal(vcx: &mut VisualTestContext, selector: &'static str) {
    let window = vcx.update(|w, _| w.viewport_size());
    for _ in 0..40 {
        let bounds = vcx
            .debug_bounds(selector)
            .unwrap_or_else(|| panic!("nothing drawn as {selector}"));
        if bounds.bottom() <= window.height && bounds.top() >= px(0.) {
            return;
        }
        let main = vcx.debug_bounds("main").expect("the main column");
        let step = if bounds.top() < px(0.) { 300. } else { -300. };
        vcx.simulate_event(ScrollEvent {
            position: main.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(step))),
            ..Default::default()
        });
        draw(vcx);
    }
    panic!("{selector} never came into the window");
}

/// Clicks the middle of the element drawn with `selector`, then draws the one frame the next
/// click looks for its target in.
fn click(vcx: &mut VisualTestContext, selector: &'static str) {
    let bounds = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("nothing drawn as {selector}"));
    vcx.simulate_click(bounds.center(), Modifiers::none());
    draw(vcx);
}

/// Clicks the element drawn with `selector` and lets the page take the click, without drawing
/// again: for a last click, whose result the test reads from the page.
fn last_click(vcx: &mut VisualTestContext, selector: &'static str) {
    let bounds = vcx
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("nothing drawn as {selector}"));
    vcx.simulate_click(bounds.center(), Modifiers::none());
    vcx.run_until_parked();
}

#[test]
fn a_connection_notice_fits_the_window_and_each_button_does_its_one_thing() {
    use std::path::Path;
    use temet_work_app::daemon::{Action, Limits, Place, Problem, Recovery, Start};
    use temet_work_app::setup::{Setup, State, Step};

    let (page, vcx) = page();
    let path = Path::new("/run/user/1000/temet-work/daemon.sock");
    let problem = Problem::NoSocket { path: path.into() };
    let pressed = Rc::new(RefCell::new(Vec::new()));
    let into = pressed.clone();
    let show = |vcx: &mut VisualTestContext, start: Start, setup: Option<Setup>| {
        let recovery = Recovery {
            place: Place::Local,
            start,
            setup,
            ..Recovery::default()
        };
        page.update(vcx, |p, cx| {
            view_map::show_with(p, None, None, Some(&problem), path, 0, &recovery);
            p.apply(cx);
        });
        draw(vcx);
    };
    page.update(vcx, |p, cx| {
        *p = Project::blank(None);
        p.set_on_notice(move |action, _| into.borrow_mut().push(action));
        p.changed(cx);
    });
    let command = "temet-work database start";
    let setup = Setup {
        service: true,
        steps: vec![Step {
            name: "Database",
            state: State::Missing,
            found: "No database is chosen.".into(),
            command: Some(command.into()),
        }],
        ..Setup::default()
    };
    for width in [1440., 600., 400.] {
        vcx.simulate_resize(gpui::size(px(width), px(700.)));
        show(vcx, Start::Ready, Some(setup.clone()));
        assert_eq!(vcx.debug_bounds("shell-edge").is_some(), width >= 600.);
        for selector in [
            "notice-start",
            "notice-retry",
            "notice-details",
            "setup-again",
            "setup-close",
            "setup-copy-Database",
        ] {
            let at = vcx.debug_bounds(selector).expect(selector);
            assert!(
                at.left() >= px(0.) && at.right() <= px(width) && at.bottom() <= px(700.),
                "{selector} at {width}: {at:?}"
            );
        }
    }
    for (selector, want) in [
        ("notice-start", Action::Start),
        ("notice-retry", Action::Retry),
        ("setup-again", Action::Setup),
        ("setup-close", Action::CloseSetup),
        ("setup-copy-Database", Action::Copy(command.into())),
    ] {
        click(vcx, selector);
        assert_eq!(pressed.take(), [want], "{selector}");
    }
    let closed = vcx.debug_bounds("setup-again").expect("the setup").top();
    click(vcx, "notice-details");
    let open = vcx.debug_bounds("setup-again").expect("the setup").top();
    assert!(open > closed, "the details take room over the setup");
    assert!(
        pressed.borrow().is_empty(),
        "the details are the page's own"
    );

    show(vcx, Start::Starting, None);
    last_click(vcx, "notice-start");
    assert!(pressed.borrow().is_empty(), "nothing while it starts");
    assert!(vcx.debug_bounds("setup-again").is_none());
    assert!(vcx.debug_bounds("hold-button").is_none(), "nothing to hold");
    let mut empty = sample::world();
    empty.projects.clear();
    let partial = Recovery {
        limits: Limits {
            left_out: ["semaphore".to_string()].into(),
            ..Limits::default()
        },
        ..Recovery::default()
    };
    page.update(vcx, |p, cx| {
        view_map::show_with(p, Some(&empty), None, None, path, 0, &partial);
        assert!(!p.unsent());
        p.apply(cx);
    });
    draw(vcx);
    assert!(vcx.debug_bounds("hold-button").is_some(), "it answers");
    assert!(
        vcx.debug_bounds("notice-details").is_some(),
        "both are told"
    );
    last_click(vcx, "projects-add-project");
    page.update(vcx, |p, _| {
        assert!(p.adding().is_some());
        assert!(p.unsent(), "an open form keeps the window");
    });
    assert!(pressed.borrow().is_empty(), "the dialog is the page's own");
}

#[test]
fn the_pane_has_cards_and_no_tabs() {
    use temet_work_app::composites::issues::pane_parts::Action;
    let (page, vcx) = page();
    let sent = Rc::new(RefCell::new(Vec::<Command>::new()));
    let into = sent.clone();
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    page.update(vcx, |p, cx| {
        p.set_view(Some(sample::pane_project_view()));
        p.select(&"ankh-morpork/watch#12".into());
        p.set_sender(move |command, _| {
            into.borrow_mut().push(command.clone());
            gpui::Task::ready(sample::pane_answer(&command))
        });
        p.changed(cx);
    });
    for width in [1440., 360.] {
        vcx.simulate_resize(gpui::size(px(width), px(2200.)));
        draw(vcx);
        assert!(vcx.debug_bounds("pane-card-Plan").is_some());
        assert!(vcx.debug_bounds("pane-card-Decisions").is_some());
        assert!(vcx.debug_bounds("tab-plan").is_none());
        let mut bounds = |selector| vcx.debug_bounds(selector).expect(selector);
        let key = bounds("pane-tracker");
        assert_eq!(key.left(), bounds("pane-title").left(), "width {width}");
        if width == 1440. {
            assert_eq!(key.top(), bounds("pane-meta-0").top());
        }
        let title = bounds("pane-title");
        let level = title.top() + px(8.);
        let left = Some(gpui::MouseButton::Left);
        vcx.simulate_mouse_down(
            point(title.left() + px(1.), level),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        vcx.simulate_mouse_move(point(title.right(), level), left, Modifiers::none());
        vcx.simulate_mouse_up(
            point(title.right(), level),
            gpui::MouseButton::Left,
            Modifiers::none(),
        );
        draw(vcx);
        let selected = vcx.update(gpui_base::TextSelection::selected_text);
        assert!(!selected.trim().is_empty(), "the title, width {width}");
        let mut bounds = |selector| vcx.debug_bounds(selector).expect(selector);
        let passed = bounds("check-ankh-morpork/watch-57-0-slot");
        let failed = bounds("check-ankh-morpork/watch-57-1-slot");
        assert_eq!(passed.size, gpui::size(px(11.), px(11.)));
        assert_eq!(passed.size, failed.size);
        assert_eq!(passed.left(), failed.left());
        assert_eq!(
            bounds("check-ankh-morpork/watch-57-0").left(),
            bounds("check-ankh-morpork/watch-57-1").left()
        );
        let note = bounds("note-0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b");
        assert_eq!(
            note.left(),
            bounds("note-meta-0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b").left()
        );
        let activity = bounds("activity-entry-0");
        for selector in ["activity-0", "pane-earlier"] {
            let link = bounds(selector);
            assert_eq!(link.left(), activity.left(), "{selector}, width {width}");
            assert!(
                link.size.width < activity.size.width,
                "{selector} is not stretched"
            );
        }
    }
    vcx.simulate_resize(gpui::size(px(1440.), px(2200.)));
    draw(vcx);
    for selector in ["note-0193a1b2-7c3d-4e4f-8a5b-6c7d8e9f0a1b", "activity-0"] {
        click(vcx, selector);
        assert!(vcx.read_entity(&page, |p, _| {
            p.pane_reads
                .expanded
                .as_ref()
                .is_some_and(|(_, text)| text.contains("Carrot checked each post."))
        }));
        page.update(vcx, |p, cx| p.pane_action(Action::CloseText, cx));
        draw(vcx);
    }
    click(vcx, "check-ankh-morpork/watch-57-1");
    assert!(vcx.read_entity(&page, |p, _| {
        p.pane_reads
            .expanded
            .as_ref()
            .is_some_and(|(_, text)| text.contains("one lamp has no oil"))
    }));
    page.update(vcx, |p, cx| p.pane_action(Action::CloseText, cx));
    draw(vcx);
    click(vcx, "pane-earlier");
    assert_eq!(
        sent.borrow()
            .iter()
            .filter(|command| matches!(command,
                Command::Timeline { before: Some(cursor), .. } if cursor == "48"
            ))
            .count(),
        1
    );
    assert!(vcx.debug_bounds("pane-earlier").is_none());
}

#[test]
fn board_and_list_switch_what_is_drawn_and_group_by_shows_on_the_list_only() {
    let (page, vcx) = page();
    assert_eq!(vcx.read_entity(&page, |p, _| p.mode()), ViewMode::List);
    assert!(
        vcx.debug_bounds("option-milestone").is_some(),
        "Group by on the list"
    );
    assert!(vcx.debug_bounds("board").is_none());
    assert!(vcx.debug_bounds("issue-clacks#212").is_some());

    click(vcx, "option-board");
    assert_eq!(vcx.read_entity(&page, |p, _| p.mode()), ViewMode::Board);
    assert!(vcx.debug_bounds("board").is_some(), "the issues as a board");
    assert!(
        vcx.debug_bounds("option-milestone").is_none(),
        "no Group by on the board"
    );
    assert!(vcx.debug_bounds("issue-clacks#212").is_none(), "no table");

    click(vcx, "option-list");
    assert!(vcx.debug_bounds("board").is_none());
    assert!(
        vcx.debug_bounds("group-fixing").is_none(),
        "by milestone at first"
    );
    click(vcx, "option-stage");
    assert_eq!(vcx.read_entity(&page, |p, _| p.grouping()), Grouping::Stage);
    assert!(
        vcx.debug_bounds("group-fixing").is_some(),
        "one table under a row per stage"
    );
    assert!(vcx.debug_bounds("issue-clacks#212").is_some());
    last_click(vcx, "option-milestone");
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.grouping()),
        Grouping::Milestone
    );
}

#[test]
fn a_click_or_enter_on_a_row_opens_its_issue_in_the_pane() {
    let (page, vcx) = page();
    reveal(vcx, "issue-clacks#210");
    click(vcx, "issue-clacks#208");
    let selected = vcx.read_entity(&page, |p, _| p.selected().cloned());
    assert_eq!(selected.as_deref(), Some("clacks#208"));
    vcx.update(|window, cx| window.focus_next(cx));
    draw(vcx);
    vcx.simulate_keystrokes("enter");
    vcx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse("enter").expect("a key"),
    });
    draw(vcx);
    let selected = vcx.read_entity(&page, |p, _| p.selected().cloned());
    assert_eq!(selected.as_deref(), Some("clacks#210"));
}

#[test]
fn q_closes_the_pane_and_a_click_on_a_row_opens_it_again() {
    let (page, vcx) = page();
    assert!(vcx.debug_bounds("side").is_some());
    vcx.simulate_keystrokes("q");
    draw(vcx);
    assert_eq!(vcx.read_entity(&page, |p, _| p.selected().cloned()), None);
    assert!(vcx.debug_bounds("side").is_none(), "no pane");
    reveal(vcx, "issue-clacks#215");
    click(vcx, "issue-clacks#215");
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.selected().cloned())
            .as_deref(),
        Some("clacks#215")
    );
    assert!(vcx.debug_bounds("side").is_some());
    last_click(vcx, "pane-close-clacks#215");
    assert_eq!(vcx.read_entity(&page, |p, _| p.selected().cloned()), None);
}

#[test]
fn the_panes_head_stays_at_its_top_while_the_pane_scrolls() {
    let (_, vcx) = page();
    draw(vcx);
    let head = vcx.debug_bounds("pane-head").expect("the head");
    let side = vcx.debug_bounds("side").expect("the pane");
    assert_eq!(head.top(), side.top());
    let tabs = vcx.debug_bounds("pane-card-Plan").expect("the plan");
    let scroll = vcx.debug_bounds("pane-scroll").expect("the scroll area");
    vcx.simulate_event(ScrollEvent {
        position: scroll.center(),
        delta: ScrollDelta::Pixels(point(px(0.), px(-400.))),
        ..Default::default()
    });
    draw(vcx);
    let moved = vcx.debug_bounds("pane-card-Plan").expect("the plan");
    assert!(moved.top() < tabs.top(), "the content scrolled");
    let head = vcx.debug_bounds("pane-head").expect("the head");
    assert_eq!(head.top(), side.top(), "the head stayed put");
    assert!(
        vcx.debug_bounds("pane-scroll").unwrap().top() >= head.bottom(),
        "nothing passes over the head: it clips its own area"
    );
}

#[test]
fn a_waits_for_key_opens_that_issue() {
    let (page, vcx) = page();
    reveal(vcx, "issue-clacks#219");
    click(vcx, "issue-clacks#219");
    settle(vcx);
    last_click(vcx, "waits-for-clacks#215");
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.selected().cloned())
            .as_deref(),
        Some("clacks#215")
    );
}

#[test]
fn on_the_board_the_pane_lies_over_it_and_on_the_list_it_takes_a_column() {
    let (page, vcx) = page();
    let main_with_pane = vcx
        .debug_bounds("main")
        .expect("the main column")
        .size
        .width;
    vcx.simulate_keystrokes("q");
    draw(vcx);
    let main_alone = vcx
        .debug_bounds("main")
        .expect("the main column")
        .size
        .width;
    assert!(
        main_with_pane < main_alone,
        "on the list the pane takes a column: {main_with_pane:?} < {main_alone:?}"
    );

    click(vcx, "option-board");
    let board_alone = vcx.debug_bounds("board").expect("the board").size.width;
    vcx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.select(&"clacks#219".into());
            cx.notify();
        })
    });
    draw(vcx);
    assert!(vcx.debug_bounds("side").is_some(), "the pane is open");
    let board_with_pane = vcx.debug_bounds("board").expect("the board").size.width;
    assert_eq!(board_with_pane, board_alone, "the board keeps its width");
    let main = vcx
        .debug_bounds("main")
        .expect("the main column")
        .size
        .width;
    assert_eq!(main, main_alone, "the pane lies over the main column");
    let side = vcx.debug_bounds("side").expect("the pane");
    let mut under = 0;
    for n in 205..230 {
        let card = vcx.debug_bounds(named(format!("card-clacks#{n}")));
        if let Some(card) = card.filter(|card| side.contains(&card.center())) {
            vcx.simulate_click(card.center(), Modifiers::none());
            draw(vcx);
            let selected = vcx.read_entity(&page, |p, _| p.selected().cloned());
            assert_eq!(selected.as_deref(), Some("clacks#219"), "#{n} is covered");
            under += 1;
        }
    }
    assert!(under > 0, "a card lies under the pane");
    vcx.simulate_resize(gpui::size(px(360.), px(800.)));
    draw(vcx);
    let side = vcx.debug_bounds("side").expect("the narrow pane");
    assert_eq!(side.left(), px(0.));
    assert_eq!(side.size.width, px(360.));
    assert!(vcx.debug_bounds("main").is_none());
    vcx.simulate_keystrokes("q");
    draw(vcx);
    assert!(vcx.debug_bounds("side").is_none());
    assert!(vcx.debug_bounds("main").is_some());
}

/// A check list in a column as wide as the pane's, outlined for the test to measure: a check
/// whose done-when runs past three lines, then a short one.
struct LongChecks;

impl gpui::Render for LongChecks {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let check = |done_when: &str, proven_by: &str| PlanCheck {
            done_when: done_when.to_string().into(),
            proven_by: proven_by.to_string().into(),
            status: Some(Status::Passed),
            status_text: None,
        };
        div()
            .w(theme::size::col_right(cx, px(1440.)))
            .debug_selector(|| "checks".into())
            .child(CheckList::new(
                "list",
                vec![
                    check(
                        "A message sent from Ankh-Morpork to Genua over the eight towers of the \
                         coast line arrives with the X-Clacks-Overhead field exactly as the \
                         sending tower set it, when the message is rerouted by the Hub, when it \
                         waits at a tower during fog, and when a tower on the way restarts.",
                        "cargo nextest run -p clacks-network overhead",
                    ),
                    check(
                        "No setting turns the copy off on any tower.",
                        "grep for overhead in the tower config schema finds no key",
                    ),
                ],
            ))
    }
}

#[test]
fn plus_opens_a_long_check_and_minus_closes_it() {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
    });
    let (_, vcx) = cx.add_window_view(|window, cx| {
        let checks = cx.new(|_| LongChecks);
        Root::new(checks, window, cx)
    });
    draw(vcx);
    draw(vcx);
    let height = |vcx: &mut VisualTestContext| {
        vcx.debug_bounds("checks")
            .expect("the list is drawn")
            .size
            .height
    };
    let closed = height(vcx);
    click(vcx, "list-check-0-toggle");
    let open = height(vcx);
    assert!(open > closed, "open {open:?}, closed {closed:?}");
    click(vcx, "list-check-0-toggle");
    assert_eq!(height(vcx), closed);
    click(vcx, "list-check-1-toggle");
    assert_eq!(height(vcx), closed);
}

/// A test app with the faces and the dark theme, for a part drawn on its own.
fn part_cx() -> &'static mut TestAppContext {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
    });
    cx
}

/// Clicks a text field and types into it.
fn type_into(vcx: &mut VisualTestContext, selector: &'static str, text: &str) {
    click(vcx, selector);
    vcx.simulate_input(text);
    draw(vcx);
}

/// Two decisions in the pane's width: one with two other options, one with a single other
/// option. Each overturn it hands back is kept.
struct Decisions {
    choices: Rc<RefCell<Vec<(String, OverturnChoice)>>>,
}

impl gpui::Render for Decisions {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let option = |id: &str, label: &str| DecisionOption {
            id: id.to_string().into(),
            label: label.to_string().into(),
        };
        let decision = |options: Vec<DecisionOption>| Decision {
            question: Some("How many towers should the test send a message through?".into()),
            took: "8".into(),
            by: "refiner-66".into(),
            issue: None,
            at: None,
            cost: Some(UndoCost::Low),
            weighed: Vec::new(),
            why: Some("Eight covers the longest line in use.".into()),
            options,
            overturn_before: Some("merge".into()),
            overturned: None,
            overturned_to: None,
            overturn_reason: None,
        };
        let row = |id: &'static str, options: Vec<DecisionOption>| {
            let choices = self.choices.clone();
            DecisionRow::new(id, decision(options)).on_overturn(move |choice, _, _| {
                choices.borrow_mut().push((id.to_string(), choice.clone()));
            })
        };
        div()
            .w(theme::size::col_right(cx, px(1440.)))
            .child(row("d1", vec![option("1", "4"), option("3", "12")]))
            .child(row("d2", vec![option("1", "Yes, on by default")]))
    }
}

#[test]
fn overturn_asks_for_an_option_and_a_reason_then_hands_them_back() {
    let cx = part_cx();
    let choices = Rc::new(RefCell::new(Vec::new()));
    let kept = choices.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| {
        let rows = cx.new(|_| Decisions { choices: kept });
        Root::new(rows, window, cx)
    });
    draw(vcx);
    assert!(vcx.debug_bounds("overturn-d1-confirm").is_none());
    click(vcx, "overturn-d1");
    assert!(
        vcx.debug_bounds("overturn-d1").is_none(),
        "the trigger gives way"
    );
    assert!(vcx.debug_bounds("overturn-d1-reason").is_some());

    click(vcx, "overturn-d1-confirm");
    click(vcx, "overturn-d1-option-3");
    click(vcx, "overturn-d1-confirm");
    assert!(choices.borrow().is_empty(), "an option alone is not enough");
    type_into(vcx, "overturn-d1-reason", "   ");
    click(vcx, "overturn-d1-confirm");
    assert!(
        choices.borrow().is_empty(),
        "a blank reason is not a reason"
    );
    type_into(
        vcx,
        "overturn-d1-reason",
        "The \u{dc}berwald line has twelve.  ",
    );
    click(vcx, "overturn-d1-confirm");
    assert_eq!(
        choices.borrow().as_slice(),
        &[(
            "d1".to_string(),
            OverturnChoice {
                option: "3".into(),
                reason: "The \u{dc}berwald line has twelve.".into(),
            }
        )]
    );

    click(vcx, "overturn-d1-cancel");
    assert!(vcx.debug_bounds("overturn-d1-reason").is_none());
    assert!(vcx.debug_bounds("overturn-d1").is_some());
    click(vcx, "overturn-d1");
    click(vcx, "overturn-d1-reason");
    vcx.simulate_input("Twelve");
    vcx.simulate_keystrokes("escape");
    draw(vcx);
    let reason = vcx.debug_bounds("overturn-d1-reason");
    assert!(reason.is_some(), "Escape drops no typed reason");
    click(vcx, "overturn-d1-cancel");
    click(vcx, "overturn-d1");
    click(vcx, "overturn-d1-reason");
    vcx.simulate_keystrokes("escape");
    draw(vcx);
    assert!(vcx.debug_bounds("overturn-d1-reason").is_none());
    assert!(vcx.debug_bounds("overturn-d1").is_some());

    click(vcx, "overturn-d2");
    assert!(
        vcx.debug_bounds("overturn-d2-option-1").is_none(),
        "no radio"
    );
    type_into(
        vcx,
        "overturn-d2-reason",
        "A tower must be able to turn it off.",
    );
    click(vcx, "overturn-d2-confirm");
    let last = choices.borrow().last().cloned();
    assert_eq!(
        last,
        Some((
            "d2".to_string(),
            OverturnChoice {
                option: "1".into(),
                reason: "A tower must be able to turn it off.".into(),
            }
        ))
    );
}

/// What RefineDialog handed back: each save's title, checks and send, and each close.
#[derive(Default)]
struct Refined {
    saves: Vec<(String, Vec<RefineCheck>, bool)>,
    closes: usize,
}

/// RefineDialog open over an empty window, for an issue with a blank title and one check.
struct Refining {
    open: bool,
    refined: Rc<RefCell<Refined>>,
}

impl gpui::Render for Refining {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let saved = self.refined.clone();
        let closed = self.refined.clone();
        let view = cx.entity();
        div().size_full().child(
            RefineDialog::new(
                "refine",
                "clacks#219",
                "",
                vec![RefineCheck {
                    done_when: "Lamps follow the clock.".into(),
                    proven_by: "cargo nextest run -p clacks-lamps clock".into(),
                }],
            )
            .is_open(self.open)
            .on_save(move |title, checks, send, _, _| {
                saved
                    .borrow_mut()
                    .saves
                    .push((title.to_string(), checks.to_vec(), send));
            })
            .on_close(move |_, cx| {
                closed.borrow_mut().closes += 1;
                view.update(cx, |v, cx| {
                    v.open = false;
                    cx.notify();
                });
            }),
        )
    }
}

#[test]
fn refine_edits_the_title_and_checks_and_hands_them_back() {
    let cx = part_cx();
    let refined = Rc::new(RefCell::new(Refined::default()));
    let kept = refined.clone();
    let view = cx.new(|_| Refining {
        open: true,
        refined: kept,
    });
    let root = view.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    draw(vcx);

    click(vcx, "refine-save");
    click(vcx, "refine-send");
    type_into(vcx, "refine-title", "   ");
    click(vcx, "refine-save");
    assert!(refined.borrow().saves.is_empty());

    type_into(vcx, "refine-title", "Night lamps follow the light  ");
    click(vcx, "refine-add");
    type_into(
        vcx,
        "refine-check-1-done-when",
        "Lamps light when the sensor reads dark.",
    );
    type_into(
        vcx,
        "refine-check-1-proven-by",
        "cargo nextest run -p clacks-lamps sensor",
    );
    click(vcx, "refine-add");
    assert!(vcx.debug_bounds("refine-check-2-done-when").is_some());
    click(vcx, "refine-check-0-delete");
    assert!(vcx.debug_bounds("refine-check-2-done-when").is_none());

    let expected = vec![RefineCheck {
        done_when: "Lamps light when the sensor reads dark.".into(),
        proven_by: "cargo nextest run -p clacks-lamps sensor".into(),
    }];
    click(vcx, "refine-save");
    click(vcx, "refine-send");
    assert_eq!(
        refined.borrow().saves,
        vec![
            (
                "Night lamps follow the light".to_string(),
                expected.clone(),
                false
            ),
            ("Night lamps follow the light".to_string(), expected, true),
        ],
        "the title trimmed, the blank check left out"
    );

    click(vcx, "refine-title");
    vcx.simulate_keystrokes("escape");
    draw(vcx);
    assert_eq!(refined.borrow().closes, 0, "Escape drops no edit");
    assert!(vcx.debug_bounds("dialog-unsaved").is_some(), "and says so");
    click(vcx, "refine-cancel");
    assert_eq!(refined.borrow().closes, 1);
    assert_eq!(refined.borrow().saves.len(), 2);
    assert!(vcx.debug_bounds("refine-title").is_none());

    vcx.update(|_, cx| {
        view.update(cx, |v, cx| {
            v.open = true;
            cx.notify();
        })
    });
    draw(vcx);
    assert!(vcx.debug_bounds("refine-check-0-done-when").is_some());
    assert!(vcx.debug_bounds("refine-check-1-done-when").is_none());
    click(vcx, "refine-save");
    assert_eq!(refined.borrow().saves.len(), 2, "the title is blank again");
    click(vcx, "refine-close");
    assert_eq!(refined.borrow().closes, 2);
}

/// An issue's pane with a close handler, beside a text field: q typed in the field is text.
struct PaneBesideAField {
    closed: Rc<RefCell<bool>>,
}

impl gpui::Render for PaneBesideAField {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let closed = self.closed.clone();
        div()
            .flex()
            .size_full()
            .child(div().w(px(300.)).child(InputGroup::new("note").fill(true)))
            .child(
                div().w(px(440.)).child(
                    IssuePane::new("clacks#219", "Night lamps switch on by the clock")
                        .on_close(move |_, _| *closed.borrow_mut() = true),
                ),
            )
    }
}

#[test]
fn q_typed_into_a_text_field_leaves_the_pane_open() {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
    });
    let closed = Rc::new(RefCell::new(false));
    let shown = closed.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|_| PaneBesideAField { closed: shown });
        Root::new(view, window, cx)
    });
    draw(vcx);
    click(vcx, "note");
    vcx.simulate_keystrokes("q");
    draw(vcx);
    assert!(!*closed.borrow(), "q went into the field");
    vcx.update(|window, cx| window.blur(cx));
    draw(vcx);
    vcx.simulate_keystrokes("q");
    draw(vcx);
    assert!(*closed.borrow());
}

/// The page with what a daemon gives the issue open in the pane, clacks#212: its id, the moves
/// it may take, an agent a person may assign to it and one on it now.
fn acting() -> (Entity<Project>, &'static mut VisualTestContext) {
    let (page, vcx) = page();
    let agent = |id: &str, on: &str| IssueActionsAgent {
        id: id.to_string().into(),
        label: id.to_string().into(),
        detail: Some(on.to_string().into()),
    };
    vcx.update(|_, cx| {
        page.update(cx, |p, _| {
            let mut view = p.view().clone();
            let detail = view
                .details
                .get_mut("clacks#212")
                .expect("clacks#212 has a pane");
            detail.id = Some(IssueId::new("clacks", "212"));
            detail.version = 12;
            detail.moves = vec!["new".into(), "ready".into(), "inspect".into()];
            detail.assignable = vec![agent("refiner-82", "clacks#224")];
            detail.assigned = vec![agent("author-71", "clacks#212")];
            detail.person_checks = vec![
                RefineCheck::new(
                    "The Quirm tower answers within a minute",
                    "cargo nextest run -p clacks quirm_answers",
                ),
                RefineCheck::new("Sam Vimes signs the log", ""),
            ];
            p.set_view(Some(view));
        })
    });
    draw(vcx);
    (page, vcx)
}

fn pane_reply(command: &Command) -> Option<String> {
    Some(
        match command {
            Command::Issue { json: true, .. } => r#"{"text":""}"#,
            Command::Ci { json: true, .. } => "[]",
            Command::Change { json: true, .. } => r#"{"pulls":[]}"#,
            Command::Timeline { json: true, .. } => r#"{"entries":[],"earlier":0,"before":null}"#,
            _ => return None,
        }
        .into(),
    )
}

/// What the page sent with its sender, and the answer the sender gives each time.
fn sending(
    page: &Entity<Project>,
    vcx: &mut VisualTestContext,
    answer: Result<&'static str, &'static str>,
) -> Rc<RefCell<Vec<Command>>> {
    let sent: Rc<RefCell<Vec<Command>>> = Rc::default();
    let into = sent.clone();
    vcx.update(|_, cx| {
        page.update(cx, |p, _| {
            p.set_sender(move |command, _| {
                if let Some(reply) = pane_reply(&command) {
                    return gpui::Task::ready(Ok(reply));
                }
                into.borrow_mut().push(command);
                gpui::Task::ready(answer.map(String::from).map_err(String::from))
            })
        })
    });
    sent
}

#[test]
fn move_to_ready_sends_the_move_and_shows_a_refusal_in_a_danger_toast() {
    let (page, vcx) = acting();
    let why = "clacks#212 is being fixed: its author is at work";
    let sent = sending(&page, vcx, Err(why));
    assert!(
        vcx.debug_bounds("move-to").is_none(),
        "the menu starts closed"
    );
    click(vcx, "issue-actions");
    assert!(vcx.read_entity(&page, |p, _| p.actions_open()));
    click(vcx, "move-to");
    assert!(vcx.debug_bounds("move-to-new").is_some());
    assert!(vcx.debug_bounds("move-to-working").is_none());
    assert!(vcx.debug_bounds("move-to-inspect").is_some());
    last_click(vcx, "move-to-ready");
    assert_eq!(
        sent.borrow().as_slice(),
        [Command::Move {
            guard: Guard {
                expect: Some(Version::Revision(12)),
                force: false
            },
            issue: IssueId::new("clacks", "212"),
            stage: "ready".into(),
        }]
    );
    let (toast, intent, open) = vcx.read_entity(&page, |p, _| {
        (p.toast().cloned(), p.toast_intent(), p.actions_open())
    });
    assert_eq!(toast.as_deref(), Some(why));
    assert_eq!(intent, Some(Intent::Danger));
    assert!(!open, "the menu closes once a stage is picked");
}

#[test]
fn an_accepted_move_says_what_the_daemon_said_in_the_plain_toast() {
    let (page, vcx) = acting();
    let said = "clacks#212 is new; the move dropped its pull request 212, which is left open on \
                the code host for you to close or reuse";
    let sent = sending(&page, vcx, Ok(said));
    click(vcx, "issue-actions");
    click(vcx, "move-to");
    last_click(vcx, "move-to-new");
    assert_eq!(sent.borrow().len(), 1);
    let (toast, intent) = vcx.read_entity(&page, |p, _| (p.toast().cloned(), p.toast_intent()));
    assert_eq!(toast.as_deref(), Some(said));
    assert_eq!(intent, Some(Intent::None));
}

#[test]
fn a_press_outside_the_open_menu_closes_it_and_sends_nothing() {
    let (page, vcx) = acting();
    let sent = sending(&page, vcx, Ok("unused"));
    click(vcx, "issue-actions");
    assert!(vcx.read_entity(&page, |p, _| p.actions_open()));
    let main = vcx.debug_bounds("main").expect("the main column");
    vcx.simulate_click(main.origin + point(px(4.), px(4.)), Modifiers::none());
    vcx.run_until_parked();
    assert!(!vcx.read_entity(&page, |p, _| p.actions_open()));
    click(vcx, "issue-actions");
    vcx.simulate_keystrokes("escape");
    draw(vcx);
    assert!(!vcx.read_entity(&page, |p, _| p.actions_open()), "Escape");
    assert!(sent.borrow().is_empty());
}

#[test]
fn the_actions_menu_has_refine_before_move_to_then_assign_and_unassign() {
    let (_, vcx) = acting();
    click(vcx, "issue-actions");
    let refine = vcx.debug_bounds("issue-actions-refine").expect("Refine");
    let move_to = vcx.debug_bounds("move-to").expect("Move to");
    let assign = vcx.debug_bounds("issue-actions-assign").expect("Assign");
    let unassign = vcx
        .debug_bounds("issue-actions-unassign")
        .expect("Unassign");
    assert!(refine.bottom() <= move_to.top(), "Refine comes first");
    assert!(move_to.bottom() <= assign.top() && assign.bottom() <= unassign.top());
}

#[test]
fn an_issue_the_daemon_gave_no_id_has_no_actions_button() {
    let (page, vcx) = page();
    vcx.update(|_, cx| {
        page.update(cx, |p, _| {
            let mut view = p.view().clone();
            for detail in view.details.values_mut() {
                detail.id = None;
            }
            p.set_view(Some(view));
        })
    });
    draw(vcx);
    assert!(vcx.debug_bounds("issue-actions").is_none());
}

#[test]
fn assign_sends_the_agent_picked_from_the_actions_menu() {
    let (page, vcx) = acting();
    let said = "refiner-82 works on clacks#212 now, moved from clacks#224";
    let sent = sending(&page, vcx, Ok(said));
    click(vcx, "issue-actions");
    click(vcx, "issue-actions-assign");
    assert!(vcx.debug_bounds("assign-refiner-82").is_some());
    assert!(vcx.debug_bounds("assign-author-71").is_none());
    last_click(vcx, "assign-refiner-82");
    assert_eq!(
        sent.borrow().as_slice(),
        [Command::Assign {
            issue: IssueId::new("clacks", "212"),
            agent: AgentId::new("refiner-82"),
        }]
    );
    let (toast, intent, open) = vcx.read_entity(&page, |p, _| {
        (p.toast().cloned(), p.toast_intent(), p.actions_open())
    });
    assert_eq!(toast.as_deref(), Some(said));
    assert_eq!(intent, Some(Intent::None));
    assert!(!open, "the menu closes once an agent is picked");
}

#[test]
fn unassign_sends_the_agent_picked_from_the_actions_menu() {
    let (page, vcx) = acting();
    let sent = sending(&page, vcx, Ok("unassigned"));
    click(vcx, "issue-actions");
    click(vcx, "issue-actions-unassign");
    last_click(vcx, "unassign-author-71");
    assert_eq!(
        sent.borrow().as_slice(),
        [Command::Unassign {
            issue: IssueId::new("clacks", "212"),
            agent: AgentId::new("author-71"),
        }]
    );
}

#[test]
fn a_refused_assign_shows_the_daemon_reply_in_a_danger_toast() {
    let why = "refiner-82 is a refiner, and clacks#212 is being fixed: it needs no refiner now";
    let (page, vcx) = acting();
    sending(&page, vcx, Err(why));
    click(vcx, "issue-actions");
    click(vcx, "issue-actions-assign");
    last_click(vcx, "assign-refiner-82");
    let (toast, intent) = vcx.read_entity(&page, |p, _| (p.toast().cloned(), p.toast_intent()));
    assert_eq!(
        toast.as_deref(),
        Some(format!("Assign refiner-82 to clacks#212: {why}").as_str())
    );
    assert_eq!(intent, Some(Intent::Danger));
}

/// One command the page sent, and where its answer goes.
type Held = (
    Command,
    futures_channel::oneshot::Sender<Result<String, String>>,
);

/// A sender that keeps each command and answers it only when the test does, so the test sees
/// the dialog busy while the daemon has not answered.
fn holding(page: &Entity<Project>, vcx: &mut VisualTestContext) -> Rc<RefCell<Vec<Held>>> {
    let held: Rc<RefCell<Vec<Held>>> = Rc::default();
    let into = held.clone();
    vcx.update(|_, cx| {
        page.update(cx, |p, _| {
            p.set_sender(move |command, cx| {
                if let Some(reply) = pane_reply(&command) {
                    return gpui::Task::ready(Ok(reply));
                }
                let (answer, answered) = futures_channel::oneshot::channel();
                into.borrow_mut().push((command, answer));
                cx.spawn(async move |_| {
                    answered
                        .await
                        .unwrap_or_else(|_| Err("the test dropped the answer".into()))
                })
            })
        })
    });
    held
}

/// Answers the one command the page sent with `answer`, and gives the command.
fn answer(
    vcx: &mut VisualTestContext,
    held: &Rc<RefCell<Vec<Held>>>,
    answer: Result<&str, &str>,
) -> Command {
    let (command, to) = {
        let mut held = held.borrow_mut();
        assert_eq!(held.len(), 1, "one command sent");
        held.remove(0)
    };
    to.send(answer.map(String::from).map_err(String::from))
        .expect("the page waits for the answer");
    draw(vcx);
    command
}

/// Opens Refine on the issue in the pane from its actions button.
fn open_refine(vcx: &mut VisualTestContext) {
    click(vcx, "issue-actions");
    click(vcx, "issue-actions-refine");
}

/// Puts `text` in the field drawn as `selector` in place of what it holds, as the person does:
/// a click in it, select all, then typing.
fn type_in(vcx: &mut VisualTestContext, selector: &'static str, text: &str) {
    click(vcx, selector);
    vcx.simulate_keystrokes("secondary-a");
    vcx.simulate_input(text);
    draw(vcx);
}

fn refine_sending(vcx: &mut VisualTestContext, page: &Entity<Project>) -> Option<Sending> {
    vcx.read_entity(page, |p, _| p.refining().and_then(|r| r.sending))
}

/// The checks Refine opened with, as `refine` sends them.
fn opened_checks(vcx: &mut VisualTestContext, page: &Entity<Project>) -> Vec<RefineCheck> {
    vcx.read_entity(page, |p, _| {
        p.refining()
            .map(|r| r.opened.1.clone())
            .expect("the dialog is open")
    })
}

#[test]
fn save_sends_refine_with_the_edited_title_and_checks() {
    let (page, vcx) = acting();
    let held = holding(&page, vcx);
    open_refine(vcx);
    let opened = opened_checks(vcx, &page);
    assert!(!opened.is_empty(), "it opens with the plan's checks");

    type_in(vcx, "refine-title", "Mend Quirm");
    click(vcx, "refine-add");
    let n = opened.len();
    let field: &'static str = format!("refine-check-{n}-done-when").leak();
    type_in(vcx, field, "They close");
    click(vcx, "refine-save");

    assert_eq!(refine_sending(vcx, &page), Some(Sending::Save));
    let sent = answer(vcx, &held, Ok("refined clacks#212"));
    let mut checks: Vec<Check> = opened
        .iter()
        .map(|c| Check::new(c.done_when.trim(), c.proven_by.trim()))
        .collect();
    checks.push(Check::new("They close", ""));
    assert_eq!(
        sent,
        Command::Refine {
            issue: IssueId::new("clacks", "212"),
            title: Some("Mend Quirm".into()),
            checks: Some(checks),
            send: false,
        }
    );
    assert!(vcx.read_entity(&page, |p, _| p.refining().is_none()));
    let back = vcx.update(|window, cx| {
        let focus = page.update(cx, |p, cx| p.actions_focus(cx));
        focus.is_focused(window)
    });
    assert!(back, "the focus is back on the actions button");
}

#[test]
fn save_and_send_adds_send_and_a_title_alone_keeps_the_checks() {
    let (page, vcx) = acting();
    let held = holding(&page, vcx);
    open_refine(vcx);
    type_in(vcx, "refine-title", "Mend Quirm");
    click(vcx, "refine-send");
    assert_eq!(refine_sending(vcx, &page), Some(Sending::SaveAndSend));
    assert_eq!(
        answer(vcx, &held, Ok("sent clacks#212 to a refiner")),
        Command::Refine {
            issue: IssueId::new("clacks", "212"),
            title: Some("Mend Quirm".into()),
            checks: None,
            send: true,
        },
        "a title edit alone sends no checks"
    );
    assert!(vcx.read_entity(&page, |p, _| p.refining().is_none()));

    open_refine(vcx);
    click(vcx, "refine-send");
    assert_eq!(
        answer(vcx, &held, Ok("sent")),
        Command::Refine {
            issue: IssueId::new("clacks", "212"),
            title: None,
            checks: None,
            send: true,
        }
    );
    assert!(vcx.read_entity(&page, |p, _| p.refining().is_none()));
}

#[test]
fn a_refusal_shows_its_reason_and_keeps_the_draft() {
    let why = "the daemon is held: resume it, or Save without send";
    let (page, vcx) = acting();
    let held = holding(&page, vcx);
    open_refine(vcx);
    type_in(vcx, "refine-title", "Mend Quirm");
    click(vcx, "refine-send");
    answer(vcx, &held, Err(why));

    let (sending, not_done) = vcx.read_entity(&page, |p, _| {
        let r = p.refining().expect("the dialog stays open");
        (r.sending, r.not_done.clone())
    });
    assert_eq!(sending, None, "the buttons are free again");
    assert_eq!(not_done.as_deref(), Some(why));
    assert!(
        vcx.debug_bounds("refine-not-done").is_some(),
        "the reason is drawn in the dialog"
    );
    click(vcx, "refine-send");
    let again = answer(vcx, &held, Ok("sent"));
    assert!(
        matches!(&again, Command::Refine { title: Some(t), .. } if t == "Mend Quirm"),
        "{again:?}"
    );
}

#[test]
fn save_with_nothing_changed_or_no_title_sends_nothing() {
    let (page, vcx) = acting();
    let held = holding(&page, vcx);
    open_refine(vcx);
    click(vcx, "refine-save");
    assert!(vcx.read_entity(&page, |p, _| p.refining().is_none()));
    open_refine(vcx);
    type_in(vcx, "refine-title", " ");
    click(vcx, "refine-save");
    assert!(vcx.read_entity(&page, |p, _| {
        p.refining().is_some_and(|r| r.sending.is_none())
    }));
    assert!(held.borrow().is_empty(), "nothing was sent");
}

/// `view` in a test window, drawn twice: the board measures its width in the first frame and
/// lays its columns out to it in the next.
fn open_part<V: gpui::Render>(
    view: impl FnOnce() -> V + 'static,
) -> &'static mut VisualTestContext {
    let cx = part_cx();
    let (_, vcx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|_| view());
        Root::new(view, window, cx)
    });
    draw(vcx);
    draw(vcx);
    vcx
}

/// Lets every movement under way finish: the clock moves past the longest, then a frame.
fn settle(vcx: &mut VisualTestContext) {
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(600));
    draw(vcx);
    draw(vcx);
}

/// What the handlers of a test's parts were called with, in order.
type Calls = Rc<RefCell<Vec<String>>>;

/// An issue on a test board, with no agent.
fn board_issue(key: &str, stage: Stage) -> BoardIssue {
    BoardIssue {
        key: key.to_string().into(),
        title: format!("{key}: the clacks tower drops a message").into(),
        stage,
        column: stage.name().into(),
        agents: Vec::new(),
        decisions: 0,
        updated: Some("6 min ago".into()),
        moves: None,
        assignable: None,
    }
}

/// The test board's lanes: 0.4 open with two cards, 0.5 open with six cards at ready (four
/// shown), Backlog closed.
fn board_lanes() -> Vec<BoardLane> {
    let lane = |id: &str, open: bool, issues: Vec<BoardIssue>| BoardLane {
        id: id.to_string().into(),
        title: id.to_string().into(),
        note: None,
        default_open: open,
        issues,
    };
    vec![
        lane(
            "0.4",
            true,
            vec![
                board_issue("clacks#212", Stage::Fixing),
                board_issue("clacks#215", Stage::Working),
            ],
        ),
        lane(
            "0.5",
            true,
            (1..=6)
                .map(|n| board_issue(&format!("clacks#20{n}"), Stage::Ready))
                .collect(),
        ),
        lane(
            "Backlog",
            false,
            vec![board_issue("clacks#160", Stage::New)],
        ),
    ]
}

/// The left column's groups and a board, each part with or without its drag handlers. A move
/// or an assign changes the board's issues, as the daemon's next view would.
struct Board {
    calls: Calls,
    handlers: bool,
    lanes: Rc<RefCell<Vec<BoardLane>>>,
}

impl gpui::Render for Board {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let groups = GroupList::new(vec![GroupListGroup {
            id: "grand-trunk".into(),
            name: "grand-trunk".into(),
            note: None,
            agents: vec![GroupListAgent::new("author-71", Status::Idle)],
            empty: None,
            more: None,
        }])
        .draggable_agents(self.handlers);
        let calls = self.calls.clone();
        let mut board =
            StageBoard::new("board", self.lanes.borrow().clone()).on_open(move |key, _, _| {
                calls.borrow_mut().push(format!("open {key}"));
            });
        if self.handlers {
            let moves = self.calls.clone();
            let assigns = self.calls.clone();
            let lanes = self.lanes.clone();
            board = board
                .on_move(move |key, stage, _, _| {
                    moves.borrow_mut().push(format!("move {key} {stage}"));
                    for lane in lanes.borrow_mut().iter_mut() {
                        for issue in &mut lane.issues {
                            if &issue.key == key {
                                issue.column = stage.clone();
                            }
                        }
                    }
                })
                .on_assign(move |agent, key, _, _| {
                    assigns.borrow_mut().push(format!("assign {agent} {key}"));
                });
        }
        div()
            .w(px(1440.))
            .flex()
            .child(div().w(px(260.)).flex_none().child(groups))
            .child(div().flex_1().min_w_0().child(board))
    }
}

fn board(handlers: bool) -> (Calls, &'static mut VisualTestContext) {
    let calls = Calls::default();
    let log = calls.clone();
    let vcx = open_part(move || Board {
        calls: log,
        handlers,
        lanes: Rc::new(RefCell::new(board_lanes())),
    });
    (calls, vcx)
}

fn drawn(vcx: &mut VisualTestContext, selector: &'static str) -> bool {
    vcx.debug_bounds(selector).is_some()
}

#[test]
fn show_more_opens_a_cells_other_cards_and_show_fewer_closes_them() {
    let (_, vcx) = board(true);
    assert!(drawn(vcx, "card-clacks#204"));
    assert!(!drawn(vcx, "card-clacks#205"), "a cell shows four cards");
    click(vcx, "more-0.5-ready");
    assert!(drawn(vcx, "card-clacks#205") && drawn(vcx, "card-clacks#206"));
    click(vcx, "more-0.5-ready");
    assert!(
        drawn(vcx, "card-clacks#205"),
        "the cards Show fewer hides close before they go"
    );
    settle(vcx);
    assert!(!drawn(vcx, "card-clacks#205"));
}

#[test]
fn plus_opens_a_closed_lane_and_minus_closes_it() {
    let (_, vcx) = board(true);
    assert!(!drawn(vcx, "card-clacks#160"), "Backlog starts closed");
    click(vcx, "lane-Backlog");
    assert!(drawn(vcx, "card-clacks#160"));
    click(vcx, "lane-Backlog");
    settle(vcx);
    assert!(!drawn(vcx, "card-clacks#160"));
    click(vcx, "lane-0.4");
    settle(vcx);
    assert!(!drawn(vcx, "card-clacks#212"), "minus closes an open lane");
}

#[test]
fn a_click_or_enter_on_a_card_opens_it() {
    let (calls, vcx) = board(true);
    click(vcx, "card-clacks#212");
    assert_eq!(*calls.borrow(), ["open clacks#212"]);
    vcx.simulate_keystrokes("enter");
    vcx.simulate_keystrokes("space");
    assert_eq!(
        *calls.borrow(),
        ["open clacks#212", "open clacks#212", "open clacks#212"]
    );
}

/// A card with a menu of Refine and Move to.
struct MenuCard {
    calls: Calls,
}

impl gpui::Render for MenuCard {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        let calls = self.calls.clone();
        let opened = self.calls.clone();
        div().p(px(16.)).w(px(146.)).child(
            IssueCard::new("clacks#212", "Relays drop the GNU overhead")
                .on_open(move |_, _| opened.borrow_mut().push("open".into()))
                .menu(move |dismiss, _, _| {
                    let refined = calls.clone();
                    IssueActions::new(Stage::Fixing)
                        .on_refine(move |window, cx| {
                            refined.borrow_mut().push("refine".into());
                            dismiss(window, cx);
                        })
                        .on_move(|_, _, _| {})
                        .into_any_element()
                }),
        )
    }
}

#[test]
fn a_cards_menu_opens_from_its_button_and_an_item_closes_it() {
    let calls = Calls::default();
    let log = calls.clone();
    let vcx = open_part(move || MenuCard { calls: log });
    assert!(
        !drawn(vcx, "issue-actions-refine"),
        "the menu starts closed"
    );
    click(vcx, "card-clacks#212-actions");
    assert!(drawn(vcx, "issue-actions-refine") && drawn(vcx, "move-to"));
    assert!(
        calls.borrow().is_empty(),
        "the button does not open the card"
    );
    click(vcx, "move-to");
    assert!(
        drawn(vcx, "issue-actions-refine"),
        "a submenu's item keeps the menu open"
    );
    click(vcx, "issue-actions-refine");
    assert_eq!(*calls.borrow(), ["refine"]);
    assert!(
        !drawn(vcx, "issue-actions-refine"),
        "an item that did its work closes the menu"
    );
}

/// Drags the edge drawn as `selector` by `by`, along and down.
fn pull(vcx: &mut VisualTestContext, selector: &'static str, by: (f32, f32)) {
    let start = vcx.debug_bounds(selector).expect(selector).center();
    let (button, none) = (gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_down(start, button, none);
    for share in [0.5, 1.] {
        let at = point(start.x + px(by.0 * share), start.y + px(by.1 * share));
        vcx.simulate_mouse_move(at, button, none);
        draw(vcx);
    }
    let end = point(start.x + px(by.0), start.y + px(by.1));
    vcx.simulate_mouse_up(end, button, none);
    draw(vcx);
}

/// Presses and lets go of `key`.
fn press_key(vcx: &mut VisualTestContext, key: &'static str) {
    vcx.simulate_keystrokes(key);
    vcx.simulate_event(KeyUpEvent {
        keystroke: Keystroke::parse(key).expect("a key"),
    });
    draw(vcx);
}

/// The width of what is drawn as `selector`; none when it is not.
fn width_of(vcx: &mut VisualTestContext, selector: &'static str) -> Option<f32> {
    let bounds = vcx.debug_bounds(selector)?;
    Some(f32::from(bounds.size.width))
}

/// Whether all of `selector` is in the window, left of the pane when one lies beside the work.
fn in_reach(vcx: &mut VisualTestContext, selector: &'static str) -> bool {
    let window = vcx.update(|w, _| w.viewport_size());
    let edge = vcx.debug_bounds("side").map_or(window.width, |b| b.left());
    vcx.debug_bounds(selector)
        .is_some_and(|b| b.left() >= px(0.) && b.right() <= edge && b.top() < window.height)
}

/// Presses at the middle of `from`, moves past the drag threshold and on to the middle of `to`,
/// and lets go there. Says whether a drag was on before the release.
fn drag(vcx: &mut VisualTestContext, from: &'static str, to: &'static str) -> bool {
    let start = vcx
        .debug_bounds(from)
        .expect("the drag's start is drawn")
        .center();
    let end = vcx
        .debug_bounds(to)
        .expect("the drop's target is drawn")
        .center();
    let step = |p: gpui::Point<gpui::Pixels>, d: f32| point(p.x + px(d), p.y + px(d));
    vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(step(start, 8.), gpui::MouseButton::Left, Modifiers::none());
    draw(vcx);
    vcx.simulate_mouse_move(step(end, -1.), gpui::MouseButton::Left, Modifiers::none());
    vcx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::none());
    draw(vcx);
    let dragging = vcx.update(|_, cx| cx.has_active_drag());
    vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
    draw(vcx);
    dragging
}

#[test]
fn an_agent_dropped_on_a_card_is_assigned_to_it() {
    let (calls, vcx) = board(true);
    assert!(drag(vcx, "agent-row-author-71", "card-clacks#215"));
    assert_eq!(*calls.borrow(), ["assign author-71 clacks#215"]);
}

#[test]
fn a_card_dropped_on_another_stage_of_its_lane_moves_there_and_travels_in() {
    let (calls, vcx) = board(true);
    assert!(drag(vcx, "card-clacks#215", "cell-0.4-ready"));
    assert_eq!(*calls.borrow(), ["move clacks#215 ready"]);
    let landing = vcx.debug_bounds("card-clacks#215").expect("the moved card");
    settle(vcx);
    let landed = vcx.debug_bounds("card-clacks#215").expect("the moved card");
    let cell = vcx.debug_bounds("cell-0.4-ready").expect("the ready cell");
    assert_eq!(landed.left(), cell.left(), "it ends in the ready column");
    assert_eq!(landed.size.width, cell.size.width, "as wide as its column");
    assert_ne!(landing.origin, landed.origin, "it travelled there");
    let working = vcx
        .debug_bounds("head-working")
        .expect("the working column");
    let empty = vcx.update(|_, cx| theme::size::board_col_empty(cx));
    assert_eq!(
        working.size.width, empty,
        "a stage with no issue left is a narrow column"
    );
}

#[test]
fn a_card_dropped_on_another_lane_stays() {
    let (calls, vcx) = board(true);
    assert!(drag(vcx, "card-clacks#215", "cell-0.5-new"));
    assert!(calls.borrow().is_empty(), "{:?}", calls.borrow());
}

#[test]
fn without_handlers_nothing_can_be_dragged() {
    let (calls, vcx) = board(false);
    assert!(!drag(vcx, "agent-row-author-71", "card-clacks#215"));
    assert!(!drag(vcx, "card-clacks#215", "cell-0.4-ready"));
    assert!(
        calls.borrow().iter().all(|c| c.starts_with("open")),
        "{:?}",
        calls.borrow()
    );
}

/// A board under 600 px of other content, in a main column 500 px tall that scrolls as a whole.
struct Scrolled;

impl gpui::Render for Scrolled {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().size_full().child(
            gpui::StatefulInteractiveElement::overflow_y_scroll(div().id("main").h(px(500.)))
                .child(div().h(px(600.)))
                .child(StageBoard::new("board", board_lanes())),
        )
    }
}

#[test]
fn the_column_heads_stay_at_the_top_while_the_board_scrolls() {
    let vcx = open_part(|| Scrolled);
    assert!(
        !drawn(vcx, "board-head-stuck"),
        "the heads are in their place"
    );
    let at = vcx.debug_bounds("board").expect("the board").center();
    vcx.simulate_event(ScrollEvent {
        position: point(at.x, px(100.)),
        delta: ScrollDelta::Pixels(point(px(0.), px(-700.))),
        ..Default::default()
    });
    draw(vcx);
    draw(vcx);
    let head = vcx.debug_bounds("head-new").expect("the head row");
    assert!(head.top() < px(0.), "the head row scrolled away: {head:?}");
    let stuck = vcx
        .debug_bounds("board-head-stuck")
        .expect("a copy of the head row");
    assert_eq!(stuck.top(), px(0.), "the copy sits at the top: {stuck:?}");
}

/// A board 700 px wide, too narrow for its columns, so it scrolls sideways.
struct Narrow;

impl gpui::Render for Narrow {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div()
            .w(px(700.))
            .child(StageBoard::new("board", board_lanes()))
    }
}

#[test]
fn the_lane_names_stay_at_the_left_edge_while_the_board_scrolls_sideways() {
    let vcx = open_part(|| Narrow);
    let before = vcx.debug_bounds("lane-0.5").expect("the lane's button");
    let card = vcx.debug_bounds("card-clacks#201").expect("a card");
    let at = vcx.debug_bounds("board").expect("the board").center();
    vcx.simulate_event(ScrollEvent {
        position: at,
        delta: ScrollDelta::Pixels(point(px(-300.), px(0.))),
        ..Default::default()
    });
    draw(vcx);
    draw(vcx);
    let moved = vcx.debug_bounds("card-clacks#201").expect("a card");
    assert!(
        moved.left() < card.left(),
        "the board scrolled: {card:?} {moved:?}"
    );
    let after = vcx.debug_bounds("lane-0.5").expect("the lane's button");
    assert_eq!(after.left(), before.left(), "the lane's name stays put");
}

#[test]
fn on_the_board_a_card_the_pane_would_cover_scrolls_beside_it() {
    let (page, vcx) = page();
    click(vcx, "option-board");
    vcx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.select(&"clacks#201".into());
            cx.notify();
        })
    });
    draw(vcx);
    draw(vcx);
    draw(vcx);
    let card = vcx.debug_bounds("card-clacks#201").expect("the card");
    let side = vcx.debug_bounds("side").expect("the pane");
    assert!(
        card.right() <= side.left(),
        "the card shows beside the pane: {card:?}, pane from {:?}",
        side.left()
    );
}

/// The page on the board, its daemon taking what is sent; clacks#215 has an id, a move to ready
/// and an agent to assign.
fn acting_board() -> (Entity<Project>, &'static mut VisualTestContext) {
    let (page, vcx) = acting();
    vcx.update(|_, cx| {
        page.update(cx, |p, cx| {
            let mut view = p.view().clone();
            let detail = view
                .details
                .get_mut("clacks#215")
                .expect("clacks#215 has a pane");
            detail.id = Some(IssueId::new("clacks", "215"));
            detail.version = 15;
            detail.moves = vec!["plan".into(), "flow:ready".into(), "inspect".into()];
            view.columns = Some(
                ["plan", "implement", "ready"]
                    .map(
                        |name| temet_work_app::composites::board::stage_board::BoardColumn {
                            name: name.into(),
                            icon: IconName::Code,
                            color: None,
                            in_flow: true,
                        },
                    )
                    .to_vec(),
            );
            for issue in view.lanes.iter_mut().flat_map(|lane| &mut lane.issues) {
                issue.column = "implement".into();
                if issue.key == "clacks#215" {
                    issue.moves = Some(vec!["plan".into(), "ready".into()]);
                }
            }
            p.set_view(Some(view));
            p.set_mode(ViewMode::Board);
            p.close();
            cx.notify();
        })
    });
    draw(vcx);
    draw(vcx);
    (page, vcx)
}

#[test]
fn a_cards_menu_moves_its_own_issue() {
    let (page, vcx) = acting_board();
    let sent = sending(&page, vcx, Ok("clacks#215 is ready"));
    click(vcx, "card-clacks#215-actions");
    click(vcx, "move-to");
    click(vcx, "move-to-inspect");
    assert_eq!(
        *sent.borrow(),
        [Command::Move {
            guard: Guard {
                expect: Some(Version::Revision(15)),
                force: false
            },
            issue: IssueId::new("clacks", "215"),
            stage: "inspect".into(),
        }],
        "the card's issue, not the one in the pane"
    );
    assert!(
        !drawn(vcx, "move-to"),
        "the card's menu closes once the move is sent"
    );
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.toast().cloned()),
        Some("clacks#215 is ready".into())
    );
}

#[test]
fn a_card_dragged_to_another_stage_sends_the_move() {
    let (page, vcx) = acting_board();
    let sent = sending(&page, vcx, Ok("moved"));
    assert!(drag(vcx, "card-clacks#215", "cell-0.4-ready"));
    assert_eq!(
        *sent.borrow(),
        [Command::Move {
            guard: Guard {
                expect: Some(Version::Revision(15)),
                force: false
            },
            issue: IssueId::new("clacks", "215"),
            stage: "flow:ready".into(),
        }]
    );

    let mut previous: temet_work_view::View =
        serde_json::from_str(include_str!("../../crates/view/tests/fixtures/view.json")).unwrap();
    previous.projects.retain(|p| p.id.0 == "watch");
    previous.projects[0].stages.clear();
    previous.issues.retain(|i| i.id == "watch#4");
    let issue = &mut previous.issues[0];
    let version = issue.version;
    issue.status = Default::default();
    issue.column = None;
    issue.stages.clear();
    assert!(issue.moves.iter().any(|m| m == "implement"));
    issue.moves = vec!["plan".into(), "build".into()];
    issue.move_lanes = vec![
        temet_work_view::view::StageWord::New,
        temet_work_view::view::StageWord::Ready,
    ];
    let fallback = view_map::project_view(&previous, None, sample::NOW_MS).unwrap();
    assert!(fallback.columns.is_none());
    vcx.simulate_resize(gpui::size(px(1440.), px(900.)));
    vcx.update(|_, cx| {
        cx.set_reduce_motion(true);
        page.update(cx, |p, cx| {
            p.set_view(Some(fallback));
            cx.notify();
        });
    });
    draw(vcx);
    draw(vcx);
    sent.borrow_mut().clear();
    for (cell, stage) in [
        ("cell-The Clacks-new", "plan"),
        ("cell-The Clacks-ready", "build"),
    ] {
        assert!(drag(vcx, "card-watch#4", cell), "drag to {stage}");
        assert_eq!(
            sent.borrow_mut().drain(..).collect::<Vec<_>>(),
            [Command::Move {
                guard: Guard {
                    expect: Some(Version::Revision(version)),
                    force: false
                },
                issue: IssueId::new("watch", "4"),
                stage: stage.into(),
            }],
            "drop on {stage}"
        );
    }
}

#[test]
fn another_issue_picked_closes_the_panes_old_content_then_opens_the_new() {
    let (page, vcx) = page();
    assert!(
        !drawn(vcx, "waits-for-clacks#215"),
        "clacks#212 waits on none"
    );
    vcx.update(|_, cx| {
        page.update(cx, |p, cx| {
            p.select(&"clacks#219".into());
            cx.notify();
        })
    });
    draw(vcx);
    assert!(
        !drawn(vcx, "waits-for-clacks#215"),
        "the old content closes first, in the same pane"
    );
    assert!(drawn(vcx, "pane"), "the pane stays open");
    settle(vcx);
    assert!(
        drawn(vcx, "waits-for-clacks#215"),
        "then clacks#219's content opens"
    );
}

#[test]
fn under_reduced_motion_a_dropped_card_is_in_its_new_place_at_once() {
    let (calls, vcx) = board(true);
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    draw(vcx);
    assert!(drag(vcx, "card-clacks#215", "cell-0.4-ready"));
    assert_eq!(*calls.borrow(), ["move clacks#215 ready"]);
    draw(vcx);
    let card = vcx.debug_bounds("card-clacks#215").expect("the moved card");
    let cell = vcx.debug_bounds("cell-0.4-ready").expect("the ready cell");
    assert_eq!(card.left(), cell.left(), "no travel: it is in its cell");
}

/// What the daemon answers `read_repo` with for `github:ankh-morpork/rota` with no checkout
/// here: its name, nothing read from it, and the machine file's groups and agent. The view lists
/// grand-trunk and not pseudopolis-yard.
fn rota_says() -> RepoSays {
    RepoSays {
        repo: "github:ankh-morpork/rota".into(),
        id: "rota".into(),
        tracker: "github".into(),
        groups: vec!["grand-trunk".into(), "pseudopolis-yard".into()],
        agents: vec!["steady".into()],
        offers: ["claude", "gemini"]
            .map(|runtime| temet_work_view::role_choice::Offer {
                runtime: runtime.into(),
                models: vec!["opus".into()],
                efforts: vec!["low".into(), "high".into()],
            })
            .into(),
        ..RepoSays::default()
    }
}

/// Hands Add project a press or an edit, as the dialog does, and draws.
fn add(vcx: &mut VisualTestContext, page: &Entity<Project>, event: AddEvent) {
    vcx.update(|_, cx| page.update(cx, |p, cx| p.add_event(&event, cx)));
    draw(vcx);
}

#[test]
fn a_chosen_folder_is_enrolled_in_one_press_and_one_with_no_repository_gets_one() {
    use temet_work_view::files::Lacks;
    let (page, vcx) = page();
    let sent: Rc<RefCell<Vec<Command>>> = Rc::default();
    let says: Rc<RefCell<RepoSays>> = Rc::default();
    let (into, answer) = (sent.clone(), says.clone());
    page.update(vcx, |p, _| {
        p.set_sender(move |command, _| {
            let text = match &command {
                Command::ReadRepo { .. } => serde_json::to_string(&*answer.borrow()).unwrap(),
                Command::AddProject { .. } => "added project rota".into(),
                _ => return gpui::Task::ready(Err("not asked here".into())),
            };
            into.borrow_mut().push(command);
            gpui::Task::ready(Ok(text))
        });
    });
    let folder = std::path::Path::new("/home/vimes/src/rota");
    let source = || folder.display().to_string();
    let read = || Command::ReadRepo {
        source: source(),
        path: None,
    };
    let taken = || std::mem::take(&mut *sent.borrow_mut());
    let choose = |vcx: &mut VisualTestContext, read: RepoSays| {
        *says.borrow_mut() = read;
        page.update(vcx, |p, cx| p.enroll_folder(folder, cx));
        draw(vcx);
    };
    let defaults = AddAnswers {
        source: source(),
        authors: Some("1".into()),
        group: Some("rota".into()),
        does: vec![Step::Refine, Step::Author],
        agent: Some("steady".into()),
        ..AddAnswers::default()
    };
    let known = RepoSays {
        path: Some(source()),
        defaults: Some(Box::new(defaults.clone())),
        ..rota_says()
    };
    choose(vcx, known.clone());
    assert_eq!(taken(), [read()], "it is read as it is chosen");
    assert!(drawn(vcx, "add-says"));
    click(vcx, "add-enroll");
    let adds = |answers: AddAnswers| Command::AddProject {
        answers,
        print: false,
    };
    assert_eq!(
        taken(),
        [adds(defaults.clone())],
        "with no question answered"
    );
    assert!(drawn(vcx, "add-done") && drawn(vcx, "add-open"));
    click(vcx, "add-open");
    assert!(drawn(vcx, "add-not-done"), "the page does not list it yet");

    choose(vcx, known.clone());
    click(vcx, "add-change");
    let filled = vcx.read_entity(&page, |p, _| {
        let draft = p.adding().expect("open");
        (draft.screen, draft.answers.get("does").cloned())
    });
    assert_eq!(
        filled,
        (AddScreen::Questions, Some("refine, author".into()))
    );
    taken();

    let listed = vcx.read_entity(&page, |p, _| p.view().project.clone());
    choose(
        vcx,
        RepoSays {
            enrolled: Some(listed.to_string()),
            ..known
        },
    );
    assert!(!drawn(vcx, "add-enroll") && drawn(vcx, "add-open"));
    taken();

    for (lacks, files, makes) in [(Lacks::Git, Some(3), true), (Lacks::Host, None, false)] {
        choose(
            vcx,
            RepoSays {
                id: "rota".into(),
                path: Some(source()),
                lacks: Some(lacks),
                files,
                ..RepoSays::default()
            },
        );
        assert_eq!(taken(), [read()]);
        assert_eq!(drawn(vcx, "option-public"), makes, "{lacks:?}");
        click(vcx, "add-enroll");
        assert_eq!(taken(), [], "nothing is made before it has a name");
    }
    choose(
        vcx,
        RepoSays {
            lacks: Some(Lacks::Git),
            files: Some(3),
            ..RepoSays::default()
        },
    );
    taken();
    add(
        vcx,
        &page,
        AddEvent::Answer("create", "ankh-morpork/rota".into()),
    );
    click(vcx, "add-enroll");
    assert_eq!(
        taken(),
        [adds(AddAnswers {
            source: source(),
            create: Some("ankh-morpork/rota".into()),
            ..AddAnswers::default()
        })],
        "private unless the person says public"
    );
}

#[test]
fn add_project_asks_the_cores_questions_in_its_order_and_sends_what_add_runs() {
    let (page, vcx) = page();
    let sent: Rc<RefCell<Vec<Command>>> = Rc::default();
    let into = sent.clone();
    vcx.update(|_, cx| {
        page.update(cx, |p, _| {
            p.set_sender(move |command, _| {
                if let Some(reply) = pane_reply(&command) {
                    return gpui::Task::ready(Ok(reply));
                }
                let answer = match &command {
                    Command::ReadRepo { .. } => {
                        serde_json::to_string(&rota_says()).expect("RepoSays as JSON")
                    }
                    Command::AddProject { print: true, .. } => {
                        "# .temet-work/config.toml of the repository\n[checks]\nci = true\n".into()
                    }
                    _ => "added project rota to /home/vimes/.config/temet-work/config.toml".into(),
                };
                into.borrow_mut().push(command);
                gpui::Task::ready(Ok(answer))
            })
        })
    });
    click(vcx, "add-project");
    assert!(vcx.read_entity(&page, |p, _| p.adding().is_some()));
    add(
        vcx,
        &page,
        AddEvent::Source("github:ankh-morpork/rota".into()),
    );
    vcx.simulate_keystrokes("escape");
    draw(vcx);
    assert!(drawn(vcx, "dialog-unsaved"), "Escape keeps what was typed");
    assert!(vcx.read_entity(&page, |p, _| p.adding().is_some()));
    click(vcx, "add-read");
    assert_eq!(
        sent.borrow().last(),
        Some(&Command::ReadRepo {
            source: "github:ankh-morpork/rota".into(),
            path: None,
        })
    );
    assert!(drawn(vcx, "add-says"), "what the repository says is listed");
    click(vcx, "add-next");
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.adding().map(|d| d.screen)),
        Some(AddScreen::Questions)
    );
    assert!(drawn(vcx, "option-grand-trunk"));
    assert!(drawn(vcx, "option-pseudopolis-yard"));
    add(vcx, &page, AddEvent::Answer("group", "night-watch".into()));
    add(vcx, &page, AddEvent::Answer("agent", "steady".into()));
    assert!(drawn(vcx, "add-field-agent"));
    for flag in ["add-field-runtime", "add-field-model", "add-field-effort"] {
        assert!(!drawn(vcx, flag), "{flag} is not asked for steady");
    }
    add(vcx, &page, AddEvent::Answer("agent", "deep".into()));
    let tops: Vec<_> = QUESTIONS
        .iter()
        .map(|q| {
            let field: &'static str = Box::leak(format!("add-field-{}", q.flag).into_boxed_str());
            vcx.debug_bounds(field)
                .unwrap_or_else(|| panic!("{} is asked", q.flag))
                .top()
        })
        .collect();
    assert!(
        tops.windows(2).all(|w| w[0] < w[1]),
        "the fields are drawn in the order of files::QUESTIONS: {tops:?}"
    );
    for (flag, text) in [
        ("path", "/home/vimes/src/rota"),
        ("authors", "3"),
        ("does", "refine"),
        ("runtime", "gemini"),
        ("model", "pro"),
    ] {
        add(vcx, &page, AddEvent::Answer(flag, text.into()));
    }
    reveal(vcx, "option-claude");
    click(vcx, "option-claude");
    let model = vcx.read_entity(&page, |p, _| {
        p.adding().and_then(|d| d.answers.get("model").cloned())
    });
    assert_eq!(model, None, "another runtime drops its model");
    add(vcx, &page, AddEvent::Answer("model", "opus".into()));
    click(vcx, "add-next");
    assert!(
        !matches!(sent.borrow().last(), Some(Command::AddProject { .. })),
        "nothing is sent without the effort"
    );
    add(vcx, &page, AddEvent::Answer("effort", "high".into()));
    click(vcx, "add-next");
    let answers = AddAnswers {
        source: "github:ankh-morpork/rota".into(),
        path: Some("/home/vimes/src/rota".into()),
        id: None,
        authors: Some("3".into()),
        group: Some("night-watch".into()),
        does: vec![Step::Refine],
        agent: Some("deep".into()),
        runtime: Some("claude".into()),
        model: Some("opus".into()),
        effort: Some("high".into()),
        no_group: false,
        start: false,
        create: None,
        public: false,
    };
    assert_eq!(
        sent.borrow().last(),
        Some(&Command::AddProject {
            answers: answers.clone(),
            print: true,
        })
    );
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.adding().map(|d| d.screen)),
        Some(AddScreen::Files)
    );
    assert!(!drawn(vcx, "add-done"));
    click(vcx, "add-add");
    assert_eq!(
        sent.borrow().last(),
        Some(&Command::AddProject {
            answers,
            print: false,
        })
    );
    assert!(drawn(vcx, "add-done"), "what Add did shows in the dialog");
    assert_eq!(sent.borrow().len(), 3);
    last_click(vcx, "add-close");
    assert!(vcx.read_entity(&page, |p, _| p.adding().is_none()));
}

struct MarkHolder;

impl gpui::Render for MarkHolder {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().p(px(40.)).child(
            StateMark::new("holder", AgentState::Working)
                .stage(Some(Stage::InReview))
                .since(Some("14:02".into())),
        )
    }
}

#[test]
fn hovering_a_state_mark_shows_its_word_and_since_when() {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
    });
    let (_, holder) = cx.add_window_view(|_, _| MarkHolder);
    draw(holder);
    assert!(!drawn(holder, "tooltip-Working since 14:02"));
    let bounds = holder
        .debug_bounds("state-mark-holder")
        .expect("the mark is drawn");
    holder.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    draw(holder);
    draw(holder);
    assert!(drawn(holder, "tooltip-Working since 14:02"));
}

/// What the page told its follow hook, in order.
type Follows = Rc<RefCell<Vec<(Followed, bool)>>>;

#[test]
fn each_pane_opened_or_closed_and_each_project_chosen_tells_the_daemon_once() {
    let view: temet_work_view::View =
        serde_json::from_str(include_str!("../../crates/view/tests/fixtures/view.json"))
            .expect("the view parses");
    let follows: Follows = Rc::default();
    let into = follows.clone();
    let cx = part_cx();
    let page = cx.new(move |cx| {
        let mut page = Project::blank(None);
        page.set_follow(move |followed, on, _| into.borrow_mut().push((followed, on)));
        let path = std::path::Path::new("/run/user/1000/temet-work.sock");
        view_map::show(&mut page, Some(&view), None, path, 1_795_002_100_000);
        page.follow_shown(cx);
        page.follow_shown(cx);
        page
    });
    let root = page.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    draw(vcx);
    let issue = |key: &str| Followed::Issue(IssueId::parse(key).expect("an issue id"));
    let project = |id: &str| Followed::Project(ProjectId::new(id));
    let take = |follows: &Follows| std::mem::take(&mut *follows.borrow_mut());
    assert_eq!(
        take(&follows),
        [(project("unseen"), true), (issue("unseen#1"), true)],
        "the first view's project and the issue it opens, once"
    );
    let steps: [(&'static str, Vec<(Followed, bool)>); 5] = [
        ("pane-close-unseen#1", vec![(issue("unseen#1"), false)]),
        ("issue-unseen#1", vec![(issue("unseen#1"), true)]),
        (
            "project-watch",
            vec![
                (issue("unseen#1"), false),
                (project("unseen"), false),
                (project("watch"), true),
            ],
        ),
        ("issue-watch#2", vec![(issue("watch#2"), true)]),
        (
            "issue-watch#3",
            vec![(issue("watch#2"), false), (issue("watch#3"), true)],
        ),
    ];
    for (selector, told) in steps {
        reveal(vcx, selector);
        click(vcx, selector);
        assert_eq!(take(&follows), told, "{selector}");
    }
}

#[test]
fn manage_sends_each_edit_as_a_machine_change_and_shows_the_answer_in_a_toast() {
    let (page, vcx) = page();
    let sent = sending(&page, vcx, Ok("removed project clacks"));
    click(vcx, "project-clacks-actions");
    last_click(vcx, "project-remove-clacks");
    assert_eq!(
        sent.borrow().as_slice(),
        [Command::Machine {
            change: MachineChange::ProjectRemove {
                id: "clacks".into()
            }
        }]
    );
    let (toast, intent) = vcx.read_entity(&page, |p, _| (p.toast().cloned(), p.toast_intent()));
    assert_eq!(toast.as_deref(), Some("removed project clacks"));
    assert_eq!(intent, Some(Intent::None));

    draw(vcx);
    click(vcx, "project-clacks-actions");
    click(vcx, "project-groups-clacks");
    assert_eq!(
        vcx.read_entity(&page, |p, _| (p.managing(), p.manage_focus().cloned())),
        (true, Some("clacks".into()))
    );
    for id in [
        "manage-project-ankh",
        "manage-group-night-watch",
        "manage-agent-deep",
    ] {
        assert!(drawn(vcx, id), "{id} is a row of Manage");
    }

    let why = "quirm has no checkout on this machine";
    let sent = sending(&page, vcx, Err(why));
    let set = |change| Command::Machine { change };
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    let group = |id: &str, projects: &[&str], does: &[&str], agent: &str| {
        let kept = |list: &[&str]| (!list.is_empty()).then(|| words(list));
        MachineChange::GroupSet {
            id: id.into(),
            name: None,
            projects: kept(projects),
            milestones: None,
            does: kept(does),
            agent: (!agent.is_empty()).then(|| agent.to_string()),
        }
    };
    let edits = [
        (
            "manage-group-grand-trunk-projects-quirm",
            group("grand-trunk", &["clacks", "ankh", "quirm"], &[], ""),
        ),
        (
            "manage-group-night-watch-does-author",
            group(
                "night-watch",
                &[],
                &["author", "review", "arbitrate", "investigate"],
                "",
            ),
        ),
        (
            "manage-group-night-watch-agent-steady",
            group("night-watch", &[], &[], "steady"),
        ),
        (
            "manage-project-clacks-authors-main",
            MachineChange::ProjectSet {
                id: "clacks".into(),
                authors: Some("main".into()),
                path: None,
            },
        ),
        (
            "manage-remove-group-night-watch",
            MachineChange::GroupRemove {
                id: "night-watch".into(),
            },
        ),
        (
            "manage-remove-agent-quick",
            MachineChange::AgentRemove { id: "quick".into() },
        ),
        (
            "manage-group-grand-trunk-projects-ankh",
            group("grand-trunk", &["clacks"], &[], ""),
        ),
    ];
    for (selector, change) in &edits {
        last_click(vcx, selector);
        assert_eq!(
            sent.borrow().last(),
            Some(&set(change.clone())),
            "{selector}"
        );
    }
    assert_eq!(
        sent.borrow().len(),
        edits.len(),
        "an edit sends one command"
    );
    let (toast, intent) = vcx.read_entity(&page, |p, _| (p.toast().cloned(), p.toast_intent()));
    assert_eq!(
        toast.as_deref(),
        Some(why),
        "a refusal shows as the daemon said it"
    );
    assert_eq!(intent, Some(Intent::Danger));

    type_in(vcx, "manage-agent-deep-model", "opus-4");
    vcx.simulate_keystrokes("enter");
    draw(vcx);
    assert_eq!(
        sent.borrow().last(),
        Some(&set(MachineChange::AgentSet {
            id: "deep".into(),
            runtime: None,
            model: Some("opus-4".into()),
            effort: None,
        }))
    );
    click(vcx, "manage");
    assert!(
        !vcx.read_entity(&page, |p, _| p.managing()),
        "the Manage button closes it"
    );
}

mod milestone_list {
    use super::*;
    use serde_json::{Value, json};
    use std::collections::BTreeMap;
    use temet_work_app::components::lists::issue_line::Moving;
    use temet_work_app::composites::issues::issue_table::IssueSummary;
    use temet_work_app::list_state::IssueStatus;
    use temet_work_app::pages::part::Counts;
    use temet_work_app::pages::project::{Milestone, ProjectView};
    use temet_work_view::ids::MilestoneId;
    use temet_work_view::milestone_run::{Action, MilestoneRun, RunState};

    const REPO: &str = "ankh-morpork/watch";

    fn issue(number: u64, title: &str, milestone: &str, status: IssueStatus) -> IssueSummary {
        IssueSummary {
            squares: temet_work_app::components::lists::issue_line::loop_squares(
                Stage::Working,
                status,
            ),
            failed: None,
            key: format!("{REPO}#{number}").into(),
            title: title.to_string().into(),
            stage: Stage::Working,
            group: None,
            milestone: Some(milestone.to_string().into()),
            agents: Vec::new(),
            updated: "".into(),
            decisions: 0,
            status,
        }
    }

    fn milestone(name: &str, issues: Vec<IssueSummary>) -> Milestone {
        Milestone {
            name: name.to_string().into(),
            due: Some("12 Dec".into()),
            done: 1,
            total: issues.len() + 1,
            note: None,
            taken: true,
            issues,
            work: Vec::new(),
            run: Default::default(),
        }
    }

    /// Soul Cake, then Hogswatch, in the view's order.
    fn view(moved: bool) -> ProjectView {
        let mut soul = vec![
            issue(11, "Ring the bell", "Soul Cake", IssueStatus::Busy),
            issue(12, "Mend the kettle", "Soul Cake", IssueStatus::NotStarted),
            issue(13, "Count the lamps", "Soul Cake", IssueStatus::Waits),
            issue(14, "Sweep the yard", "Soul Cake", IssueStatus::NeedsYou),
        ];
        let mut hog = vec![issue(
            21,
            "Hang the holly",
            "Hogswatch",
            IssueStatus::Between,
        )];
        if moved {
            let mut gone = soul.remove(1);
            gone.milestone = Some("Hogswatch".into());
            hog.push(gone);
        }
        ProjectView {
            project: REPO.into(),
            title: REPO.into(),
            milestones: vec![milestone("Soul Cake", soul), milestone("Hogswatch", hog)],
            ..Default::default()
        }
    }

    /// What the daemon answers: the records and the repository it holds, and how it answers a
    /// set and a write.
    #[derive(Default)]
    struct Daemon {
        records: Vec<Value>,
        refuse_sets: Option<&'static str>,
        refuse_runs: Option<&'static str>,
        write: Option<Value>,
    }

    fn record(kind: &str, key: &str, version: u64, body: Value) -> Value {
        json!({"project": REPO, "kind": kind, "key": key, "version": version, "at_ms": 0, "body": body})
    }

    fn answer(daemon: &Daemon, command: &Command) -> Result<String, String> {
        let text = |v: Value| Ok(v.to_string());
        match command {
            Command::Records { kind, .. } => {
                let of: Vec<&Value> = daemon
                    .records
                    .iter()
                    .filter(|r| r["kind"] == *kind)
                    .collect();
                text(json!({"reply": "records", "records": of, "next": null}))
            }
            Command::Repo { .. } => text(json!({"reply": "repo", "state": {
                "labels":[{"name":"boots","color":"2777cc"}],
                "milestones": [
                    {"number": 3, "title": "Hogswatch"},
                    {"number": 4, "title": "Soul Cake"},
                ],
                "issues": [
                    {"number": 12, "version": "repo-baseline-12"},
                    {"number": 13, "version": "repo-baseline-13"},
                    {"number": 14, "version": "repo-baseline-14"},
                ],
                "closed": [{"number": 30, "title": "Light the lamps", "milestone": 3}],
            }})),
            Command::SetRecord { .. } | Command::RemoveRecord { .. } => match daemon.refuse_sets {
                Some(why) => Err(why.to_string()),
                None => text(json!({"reply": "records", "records": [], "next": null})),
            },
            Command::RunMilestone { .. }
            | Command::PauseMilestone { .. }
            | Command::ResumeMilestone { .. }
            | Command::StopMilestone { .. }
            | Command::CancelMilestoneAt { .. } => match daemon.refuse_runs {
                Some(why) => Err(why.to_string()),
                None => Ok("done".into()),
            },
            Command::Write { id, .. } => text(
                daemon
                    .write
                    .clone()
                    .unwrap_or_else(|| json!({"reply": "write", "id": id, "state": "pending"})),
            ),
            _ => Ok("done".into()),
        }
    }

    type Sent = Rc<RefCell<Vec<Command>>>;
    type Held = Rc<RefCell<Daemon>>;

    /// The list of `view` for `ankh-morpork/watch`, with a fake daemon behind its sender.
    fn list(
        view: ProjectView,
        daemon: Daemon,
    ) -> (Entity<Project>, &'static mut VisualTestContext, Sent, Held) {
        let (page, vcx) = page();
        let sent: Sent = Rc::default();
        let held: Held = Rc::new(RefCell::new(daemon));
        let (into, from) = (sent.clone(), held.clone());
        vcx.update(|_, cx| {
            page.update(cx, |p, cx| {
                p.set_sender(move |command, _| {
                    if let Some(reply) = pane_reply(&command) {
                        return gpui::Task::ready(Ok(reply));
                    }
                    let reply = answer(&from.borrow(), &command);
                    into.borrow_mut().push(command);
                    gpui::Task::ready(reply)
                });
                p.set_view(Some(view));
                p.apply(cx);
            })
        });
        for _ in 0..3 {
            draw(vcx);
        }
        (page, vcx, sent, held)
    }

    fn drawn(vcx: &mut VisualTestContext, selector: &str) -> bool {
        let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
        vcx.debug_bounds(selector).is_some()
    }

    fn top_of(vcx: &mut VisualTestContext, selector: &'static str) -> f32 {
        f32::from(vcx.debug_bounds(selector).expect("drawn").top())
    }

    fn commands(sent: &Sent) -> Vec<Command> {
        std::mem::take(&mut *sent.borrow_mut())
    }

    #[test]
    fn creating_from_the_list_sends_only_on_submit() {
        use temet_work_view::write::Write;
        let mut v = view(false);
        v.tracker_id = Some("github".into());
        v.tracker_name = Some(REPO.into());
        v.open_milestones = vec!["Soul Cake".into(), "Hogswatch".into()];
        let (page, vcx, sent, held) = list(v.clone(), Daemon::default());
        commands(&sent);
        click(vcx, "new-issue-Soul Cake");
        click(vcx, "create-issue");
        assert!(vcx.read_entity(&page, |p, _| p.issue_draft().unwrap().invalid));
        type_into(vcx, "new-title", "Polish the boots");
        vcx.simulate_keystrokes("enter");
        draw(vcx);
        vcx.simulate_input("Before the parade");
        draw(vcx);
        click(vcx, "pick-label");
        click(vcx, "label-boots");
        vcx.simulate_keystrokes("escape");
        draw(vcx);
        assert!(!drawn(vcx, "label-boots") && drawn(vcx, "new-title"));
        vcx.simulate_keystrokes("escape");
        draw(vcx);
        assert!(!drawn(vcx, "new-title"));
        reveal(vcx, "new-issue");
        click(vcx, "new-issue");
        assert_eq!(commands(&sent), []);
        vcx.simulate_keystrokes("ctrl-enter");
        draw(vcx);
        let made = commands(&sent);
        let [
            Command::Write {
                id,
                repo,
                write:
                    Write::Issue {
                        title,
                        body,
                        milestone_name: Some(m),
                        labels,
                        ..
                    },
                ..
            },
        ] = made.as_slice()
        else {
            panic!("{made:?}")
        };
        assert_eq!(
            (repo.as_str(), title.as_str(), body.as_str(), m.as_str()),
            (REPO, "Polish the boots", "Before the parade", "Soul Cake")
        );
        assert_eq!(labels, &["boots"]);
        assert!(drawn(vcx, &format!("issue-write:{id}")));
        assert!(!drawn(vcx, "new-title"));
        held.borrow_mut().write = Some(json!({"reply": "done", "text": "refused"}));
        click(vcx, "new-issue-Soul Cake");
        type_into(vcx, "new-title", "Mend the boots");
        click(vcx, "create-issue");
        let refused = commands(&sent);
        let [Command::Write { id, .. }] = refused.as_slice() else {
            panic!("{refused:?}")
        };
        let row: &'static str = format!("issue-write:{id}").leak();
        draw(vcx);
        let draft = vcx.read_entity(&page, |p, _| p.issue_draft().cloned());
        let draft = draft.expect("the form opens again");
        assert_eq!(draft.title.as_ref(), "Mend the boots", "its text is kept");
        assert!(draft.refused.is_some() && drawn(vcx, "new-issue-refused"));
        assert!(!drawn(vcx, row), "the form has taken its place");
        vcx.simulate_keystrokes("escape");
        draw(vcx);
        reveal(vcx, "new-milestone");
        click(vcx, "new-milestone");
        type_into(vcx, "milestone-title", "First watch");
        vcx.simulate_keystrokes("escape");
        draw(vcx);
        assert!(drawn(vcx, "new-milestone"));
        assert_eq!(commands(&sent), []);
        click(vcx, "new-milestone");
        type_into(vcx, "milestone-title", "Parade");
        vcx.simulate_keystrokes("enter");
        draw(vcx);
        let made = commands(&sent);
        let [
            Command::Write {
                id,
                write: Write::Milestone { title, .. },
                ..
            },
        ] = made.as_slice()
        else {
            panic!("{made:?}")
        };
        assert_eq!(title, "Parade");
        assert!(drawn(vcx, &format!("milestone-write-{id}")));
        v.tracker_id = Some("local".into());
        let (_, vcx, sent, _) = list(v, Daemon::default());
        commands(&sent);
        assert!(!drawn(vcx, "new-milestone"));
        click(vcx, "new-issue-Hogswatch");
        type_into(vcx, "new-title", "Ring the bell");
        click(vcx, "create-issue");
        assert!(
            matches!(&commands(&sent)[..],[Command::File {project,title,milestone:Some(m),part_of:None,..}] if project.0==REPO && title=="Ring the bell" && m=="Hogswatch")
        );
    }

    #[test]
    fn typing_a_number_leaves_only_that_issue_and_enter_opens_it() {
        let (page, vcx, sent, _) = list(view(false), Daemon::default());
        commands(&sent);
        for key in [11, 12, 13, 21] {
            assert!(drawn(vcx, &format!("issue-{REPO}#{key}")), "#{key}");
        }
        type_into(vcx, "list-search", "#12");
        for (key, want) in [
            (11, false),
            (12, true),
            (13, false),
            (14, false),
            (21, false),
        ] {
            assert_eq!(drawn(vcx, &format!("issue-{REPO}#{key}")), want, "#{key}");
        }
        assert!(
            !drawn(vcx, "milestone-Hogswatch"),
            "a milestone left with no issue is not drawn"
        );
        assert_eq!(commands(&sent), [], "a search sends nothing");
        vcx.simulate_keystrokes("enter");
        draw(vcx);
        let opened = vcx.read_entity(&page, |p, _| p.selected().map(ToString::to_string));
        assert_eq!(opened, Some(format!("{REPO}#12")));
    }

    #[test]
    fn only_on_needs_you_hides_every_other_status() {
        let (page, vcx, sent, _) = list(view(false), Daemon::default());
        commands(&sent);
        click(vcx, "status-filter");
        let row = vcx
            .debug_bounds("check-needs_you")
            .expect("the panel is open");
        vcx.simulate_mouse_move(row.center(), None, Modifiers::none());
        draw(vcx);
        draw(vcx);
        last_click(vcx, "only-needs_you");
        let Some(Command::SetRecord {
            kind, key, body, ..
        }) = commands(&sent).pop()
        else {
            panic!("a record was set");
        };
        assert_eq!(
            (kind.as_str(), key.as_str()),
            ("view", "status/hidden"),
            "kept as one record"
        );
        assert_eq!(
            body,
            json!(["busy", "between", "waits", "not_started", "done"])
        );
        draw(vcx);
        assert!(drawn(vcx, &format!("issue-{REPO}#14")));
        assert!(!drawn(vcx, &format!("issue-{REPO}#11")));
        assert!(!drawn(vcx, &format!("issue-{REPO}#21")));
        let _ = page;
    }

    /// Presses on `from`, moves `moves` times towards `to` and lets go there.
    fn drag_in(
        vcx: &mut VisualTestContext,
        from: &'static str,
        to: &'static str,
        moves: usize,
    ) -> bool {
        let start = vcx.debug_bounds(from).expect("start").center();
        let end = vcx.debug_bounds(to).expect("target").center();
        vcx.simulate_mouse_down(start, gpui::MouseButton::Left, Modifiers::none());
        let mut was = false;
        for step in 1..=moves {
            let share = step as f32 / moves as f32;
            let at = point(
                start.x + (end.x - start.x) * share + px(1.),
                start.y + (end.y - start.y) * share + px(1.),
            );
            vcx.simulate_mouse_move(at, gpui::MouseButton::Left, Modifiers::none());
            if step == 1 {
                draw(vcx);
            }
            was |= vcx.update(|_, cx| cx.has_active_drag());
        }
        vcx.simulate_mouse_move(end, gpui::MouseButton::Left, Modifiers::none());
        draw(vcx);
        vcx.simulate_mouse_up(end, gpui::MouseButton::Left, Modifiers::none());
        draw(vcx);
        draw(vcx);
        was
    }

    fn stored() -> Vec<Value> {
        vec![
            record("order", "milestones", 7, json!([4, 3])),
            record("view", "status/hidden", 2, json!([])),
        ]
    }

    #[test]
    fn dragging_hogswatch_above_soul_cake_sends_set_record_with_the_new_order() {
        let daemon = Daemon {
            records: stored(),
            ..Default::default()
        };
        let (page, vcx, sent, held) = list(view(false), daemon);
        commands(&sent);
        assert!(
            top_of(vcx, "milestone-Soul Cake") < top_of(vcx, "milestone-Hogswatch"),
            "Soul Cake first, as stored"
        );
        assert!(drawn(vcx, &format!("issue-{REPO}#30")), "done this week");

        held.borrow_mut().refuse_sets = Some("the record is at version 9, not 7");
        assert!(drag_in(
            vcx,
            "milestone-Hogswatch",
            "milestone-Soul Cake",
            10
        ));
        let sent_now = commands(&sent);
        let sets: Vec<&Command> = sent_now
            .iter()
            .filter(|c| matches!(c, Command::SetRecord { .. }))
            .collect();
        assert_eq!(
            sets,
            [&Command::SetRecord {
                project: ProjectId::new(REPO),
                kind: "order".into(),
                key: "milestones".into(),
                body: json!([3, 4]),
                version: Some(7),
            }],
            "ten mouse moves send one command"
        );
        let (toast, intent) = vcx.read_entity(&page, |p, _| (p.toast().cloned(), p.toast_intent()));
        assert_eq!(
            toast.as_deref(),
            Some("the record is at version 9, not 7"),
            "the refusal's reason shows"
        );
        assert_eq!(intent, Some(Intent::Danger));
        assert!(
            top_of(vcx, "milestone-Soul Cake") < top_of(vcx, "milestone-Hogswatch"),
            "a refusal puts the order back"
        );
        assert!(
            sent_now
                .iter()
                .any(|c| matches!(c, Command::Records { kind, .. } if kind == "order")),
            "and the kept order is read again"
        );

        held.borrow_mut().refuse_sets = None;
        assert!(drag_in(
            vcx,
            "milestone-Hogswatch",
            "milestone-Soul Cake",
            3
        ));
        assert!(
            top_of(vcx, "milestone-Hogswatch") < top_of(vcx, "milestone-Soul Cake"),
            "an accepted drop shows at once"
        );
    }

    #[test]
    fn dropping_an_issue_on_another_milestone_sends_a_move_write() {
        let daemon = Daemon {
            records: stored(),
            ..Default::default()
        };
        let (page, vcx, sent, held) = list(view(false), daemon);
        commands(&sent);
        let key = format!("{REPO}#12");
        let moving = |vcx: &mut VisualTestContext, key: &str| {
            let key = key.to_string();
            vcx.read_entity(&page, move |p, _| p.move_of(&key))
        };
        assert!(drag_in(
            vcx,
            "issue-ankh-morpork/watch#12",
            "milestone-Hogswatch",
            4
        ));
        let sent_now = commands(&sent);
        let writes: Vec<&Command> = sent_now
            .iter()
            .filter(|c| matches!(c, Command::Write { .. }))
            .collect();
        assert!(
            matches!(
                writes.as_slice(),
                [Command::Write { repo, guard, write: temet_work_view::write::Write::Move { issue: 12, milestone: Some(3) }, .. }] if repo == REPO && guard.expect == Some(temet_work_view::version::Version::Token("repo-baseline-12".into()))
            ),
            "{writes:?}"
        );
        assert_eq!(
            sent_now
                .iter()
                .filter(|c| matches!(c, Command::SetRecord { .. }))
                .count(),
            2,
            "the order of each milestone"
        );
        assert_eq!(moving(vcx, &key), Some(Moving::Pending));

        let asked = |sent: &Sent| {
            sent.borrow()
                .iter()
                .filter(|c| matches!(c, Command::Write { .. }))
                .count()
        };
        for _ in 0..14 {
            vcx.executor()
                .advance_clock(std::time::Duration::from_secs(5));
            vcx.run_until_parked();
        }
        assert_eq!(asked(&sent), 12, "asked again every 5 s, at most 12 times");
        assert_eq!(moving(vcx, &key), None, "and then let go");
        let retries = commands(&sent);
        assert!(
            retries
                .iter()
                .filter(|c| matches!(c, Command::Write { .. }))
                .all(|c| c == writes[0]),
            "all status checks keep the original id and version"
        );

        held.borrow_mut().write = Some(json!({"reply": "write", "id": "x", "state": "failed",
            "kind": "move", "why": "Validation failed", "status": 422}));
        assert!(drag_in(
            vcx,
            "issue-ankh-morpork/watch#13",
            "milestone-Hogswatch",
            4
        ));
        assert_eq!(
            moving(vcx, &format!("{REPO}#13")),
            Some(Moving::Failed("Validation failed".into())),
            "failed, with the reason"
        );
        commands(&sent);

        held.borrow_mut().write = None;
        assert!(drag_in(
            vcx,
            "issue-ankh-morpork/watch#14",
            "milestone-Hogswatch",
            4
        ));
        assert_eq!(moving(vcx, &format!("{REPO}#14")), Some(Moving::Pending));
        vcx.update(|_, cx| {
            page.update(cx, |p, cx| {
                let mut moved = view(true);
                let mut gone = moved.milestones[0].issues.remove(2);
                gone.milestone = Some("Hogswatch".into());
                moved.milestones[1].issues.push(gone);
                p.set_view(Some(moved));
                p.apply(cx);
            })
        });
        assert_eq!(
            moving(vcx, &format!("{REPO}#14")),
            None,
            "pending clears when the view shows it moved"
        );
    }

    #[test]
    fn a_page_built_from_stored_records_draws_the_milestones_in_their_order() {
        let daemon = Daemon {
            records: vec![
                record("order", "milestones", 7, json!([3, 4])),
                record("order", "issues/4", 8, json!([13, 12, 11, 14])),
                record("view", "folded/4", 9, json!(true)),
                record("view", "status/hidden", 10, json!(["done"])),
            ],
            ..Default::default()
        };
        let (_, vcx, sent, _) = list(view(false), daemon);
        let sent = commands(&sent);
        let count = |f: fn(&Command) -> bool| sent.iter().filter(|c| f(c)).count();
        assert_eq!(count(|c| matches!(c, Command::Records { .. })), 2);
        assert_eq!(count(|c| matches!(c, Command::Repo { .. })), 1);
        assert_eq!(sent.len(), 3, "a project read is three requests");
        assert!(
            top_of(vcx, "milestone-Hogswatch") < top_of(vcx, "milestone-Soul Cake"),
            "Hogswatch first, as stored"
        );
        assert!(drawn(vcx, &format!("issue-{REPO}#21")));
        assert!(
            !drawn(vcx, &format!("issue-{REPO}#11")),
            "Soul Cake is folded"
        );
        assert!(!drawn(vcx, &format!("issue-{REPO}#30")), "Done is hidden");

        let closed = "issue-ankh-morpork/watch#30";
        let (_, vcx, _, _) = list(view(false), Daemon::default());
        assert!(!drawn(vcx, closed), "and is before a person chooses");
        let daemon = Daemon {
            records: vec![record("view", "status/hidden", 10, json!([]))],
            ..Default::default()
        };
        let (page, vcx, _, _) = list(view(false), daemon);
        click(vcx, closed);
        let open = vcx.read_entity(&page, |p, _| p.selected().cloned());
        assert_eq!(open.as_deref(), Some("ankh-morpork/watch#30"));
        assert!(drawn(vcx, "pane-close-ankh-morpork/watch#30"), "it opens");
    }

    #[test]
    fn a_milestone_of_163_issues_builds_only_rows_in_reach() {
        let many: Vec<IssueSummary> = (1..=163)
            .map(|n| {
                issue(
                    n,
                    &format!("Polish lamp {n}"),
                    "Soul Cake",
                    IssueStatus::NotStarted,
                )
            })
            .collect();
        let view = ProjectView {
            project: REPO.into(),
            title: REPO.into(),
            milestones: vec![milestone("Soul Cake", many)],
            ..Default::default()
        };
        let (_, vcx, _, _) = list(view, Daemon::default());
        let screen = f32::from(vcx.update(|w, _| w.viewport_size()).height);
        let most =
            (2. * screen / temet_work_app::components::lists::issue_line::ROW_HEIGHT) as usize + 2;
        let built = |vcx: &mut VisualTestContext| {
            (1..=163)
                .filter(|n| drawn(vcx, &format!("issue-{REPO}#{n}")))
                .collect::<Vec<u64>>()
        };
        let top = built(vcx);
        assert!(
            !top.is_empty() && top.len() <= most,
            "{} rows at the top",
            top.len()
        );
        assert_eq!(top[0], 1);
        let main = vcx.debug_bounds("main").expect("the main column");
        for _ in 0..8 {
            vcx.simulate_event(ScrollEvent {
                position: main.center(),
                delta: ScrollDelta::Pixels(point(px(0.), px(-500.))),
                ..Default::default()
            });
            draw(vcx);
        }
        for _ in 0..3 {
            draw(vcx);
        }
        let later = built(vcx);
        assert!(
            !later.is_empty() && later.len() <= most,
            "{} rows after a scroll",
            later.len()
        );
        assert!(later[0] > 20, "the rows moved with the scroll: {later:?}");
    }

    /// `view` with Hogswatch run by a person since 14:02.
    fn running(mut view: ProjectView) -> ProjectView {
        view.issues_url = Some("https://github.example.com/ankh-morpork/watch/issues".into());
        view.milestones[1].run = MilestoneRun {
            revision: 17,
            state: RunState::Running,
            since_ms: Some(1_795_874_520_000),
            until: None,
            until_stage: None,
            pending: Default::default(),
        };
        view
    }

    fn hogswatch() -> (ProjectId, MilestoneId) {
        (ProjectId::new(REPO), MilestoneId::new("Hogswatch"))
    }

    fn pause(at_ms: Option<u64>) -> Command {
        let (project, milestone) = hogswatch();
        Command::PauseMilestone {
            guard: temet_work_view::version::Guard {
                expect: Some(temet_work_view::version::Version::Revision(17)),
                force: false,
            },
            project,
            milestone,
            at_ms,
        }
    }

    fn run_until(until: Option<StageWord>) -> Command {
        let (project, milestone) = hogswatch();
        Command::RunMilestone {
            guard: temet_work_view::version::Guard {
                expect: Some(temet_work_view::version::Version::Revision(17)),
                force: false,
            },
            project,
            milestone,
            until: until.map(|word| word.name().into()),
            at_ms: None,
        }
    }

    fn run_shown(page: &Entity<Project>, vcx: &mut VisualTestContext) -> RunState {
        vcx.read_entity(page, |p, _| p.run_shown("Hogswatch"))
    }

    #[test]
    fn the_run_button_pauses_a_running_milestone_at_once() {
        let (page, vcx, sent, _) = list(running(view(false)), Daemon::default());
        commands(&sent);
        assert!(
            !drag_in(vcx, "run-Hogswatch", "milestone-Soul Cake", 5),
            "a press on the button starts no drag"
        );
        assert_eq!(commands(&sent), [], "letting go elsewhere sends nothing");
        assert_eq!(run_shown(&page, vcx), RunState::Running);
        let counts =
            |vcx: &mut VisualTestContext| vcx.read_entity(&page, |p, cx| p.part_counts(cx));
        let before = counts(vcx);
        last_click(vcx, "run-Hogswatch");
        assert_eq!(commands(&sent), [pause(None)]);
        assert_eq!(
            run_shown(&page, vcx),
            RunState::Paused,
            "the button shows the new state before any new view"
        );
        let shown = vcx.read_entity(&page, |p, _| p.milestone_shown().cloned());
        assert_eq!(shown, None, "the click does not open the card under it");
        draw(vcx);
        let (after, row) = (counts(vcx), |n: u64| format!("row:{REPO}#{n}"));
        let changes = |all: &BTreeMap<String, Counts>, n: u64| all[&row(n)].changes;
        assert_eq!(
            changes(&after, 21),
            changes(&before, 21) + 1,
            "a paused milestone's rows draw their squares dimmed"
        );
        assert_eq!(
            changes(&after, 11),
            changes(&before, 11),
            "another milestone's rows stay"
        );
    }

    #[test]
    fn a_refused_pause_toasts_and_puts_the_state_back() {
        let why = "Hogswatch is held: the daemon takes no pause while a person holds it";
        let daemon = Daemon {
            refuse_runs: Some(why),
            ..Default::default()
        };
        let (page, vcx, sent, _) = list(running(view(false)), daemon);
        commands(&sent);
        last_click(vcx, "run-Hogswatch");
        assert_eq!(commands(&sent).len(), 1);
        let (title, message, intent) = vcx.read_entity(&page, |p, _| {
            (
                p.toast_title().cloned(),
                p.toast().cloned(),
                p.toast_intent(),
            )
        });
        assert_eq!(title.as_deref(), Some("Hogswatch did not pause"));
        assert_eq!(message.as_deref(), Some(why));
        assert_eq!(intent, Some(Intent::Danger));
        assert_eq!(run_shown(&page, vcx), RunState::Running);
    }

    #[test]
    fn a_stage_in_the_menus_strip_runs_the_milestone_to_it() {
        use temet_work_app::runs;
        use temet_work_view::milestone_run::{Action, Pending};
        let mut data = running(view(false));
        let run = &mut data.milestones[1].run;
        run.until_stage = Some("plan-review".into());
        let now = run.since_ms.unwrap();
        run.pending.insert(
            Action::Run,
            Pending {
                at_ms: now + 60_000,
                until: None,
                until_stage: Some("verify-Watch".into()),
            },
        );
        assert_eq!(
            runs::state_words(run.state, None, run.until, run.until_stage.as_deref(), now),
            "Running, up to plan-review."
        );
        assert_eq!(
            runs::scheduled(&run.pending[&Action::Run], now),
            format!("{}, up to verify-Watch", runs::at_words(now + 60_000, now))
        );
        let (page, vcx, sent, _) = list(data, Daemon::default());
        commands(&sent);
        vcx.update(|_, cx| cx.set_reduce_motion(true));
        let head = vcx.debug_bounds("milestone-Hogswatch").expect("the head");
        vcx.simulate_mouse_down(head.center(), gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(head.center(), gpui::MouseButton::Right, Modifiers::none());
        draw(vcx);
        assert!(drawn(vcx, "run-menu"), "a right click opens the menu");
        assert!(!drawn(vcx, "run-squares"), "nothing is pointed at yet");
        let strip = vcx.debug_bounds("run-to-in-review").expect("the strip");
        vcx.simulate_mouse_move(strip.center(), None, Modifiers::none());
        draw(vcx);
        draw(vcx);
        assert!(drawn(vcx, "run-squares") && drawn(vcx, "run-dots"));
        assert!(drawn(vcx, "tooltip-Runs to in review"));
        last_click(vcx, "run-to-in-review");
        assert_eq!(commands(&sent), [run_until(Some(StageWord::InReview))]);
        assert!(vcx.read_entity(&page, |p, _| p.run_menu_open().is_none()));
        draw(vcx);
        vcx.simulate_mouse_down(head.center(), gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(head.center(), gpui::MouseButton::Right, Modifiers::none());
        draw(vcx);
        vcx.simulate_keystrokes("down down down down down enter");
        vcx.run_until_parked();
        assert_eq!(commands(&sent), [run_until(None)], "the end, by keys");
        draw(vcx);
        vcx.simulate_mouse_down(head.center(), gpui::MouseButton::Right, Modifiers::none());
        vcx.simulate_mouse_up(head.center(), gpui::MouseButton::Right, Modifiers::none());
        draw(vcx);
        vcx.simulate_keystrokes("escape");
        assert!(vcx.read_entity(&page, |p, _| p.run_menu_open().is_none()));
        assert_eq!(
            commands(&sent),
            [],
            "Escape closes the menu and sends nothing"
        );
    }

    #[test]
    fn the_panes_are_sized_by_drag_and_keys_fit_a_small_window_and_reset() {
        let (page, vcx, sent, _) = list(running(view(false)), Daemon::default());
        commands(&sent);
        let resize = |vcx: &mut VisualTestContext, width: f32| {
            vcx.simulate_resize(gpui::size(px(width), px(900.)));
            draw(vcx);
            draw(vcx);
        };
        resize(vcx, 1440.);
        let nav = width_of(vcx, "shell-edge").map(|_| 260.).expect("the edge");
        let issue = "issue-ankh-morpork/watch#11";
        for (open, close) in [
            ("milestone-Hogswatch", "milestone-close"),
            (issue, "pane-close-ankh-morpork/watch#11"),
        ] {
            click(vcx, open);
            assert!(drawn(vcx, close), "{open}");
            assert!(!drawn(vcx, "sizes-reset"), "{open}: the usual sizes");
            assert_eq!(width_of(vcx, "side"), Some(440.), "{open}");
            pull(vcx, "side-edge", (-100., 30.));
            assert_eq!(width_of(vcx, "side"), Some(540.), "{open}: dragged");
            press_key(vcx, "right");
            assert_eq!(width_of(vcx, "side"), Some(524.), "{open}: a key narrows");
            press_key(vcx, "left");
            assert_eq!(width_of(vcx, "side"), Some(540.), "{open}: a key widens");
            pull(vcx, "side-edge", (-2000., 0.));
            assert_eq!(width_of(vcx, "main"), Some(320.), "{open}: the work stays");
            assert!(in_reach(vcx, "option-board") && in_reach(vcx, "sizes-reset"));
            resize(vcx, 1000.);
            assert_eq!(
                width_of(vcx, "main"),
                Some(320.),
                "{open}: in a small window"
            );
            assert!(
                in_reach(vcx, "option-board"),
                "{open}: beside a small window's pane"
            );
            for small in [800., 500.] {
                resize(vcx, small);
                assert!(!drawn(vcx, "side-edge"), "{open} {small}: no room to give");
                let close = vcx.debug_bounds(close).expect(close);
                assert!(close.right() <= px(small) && close.top() >= px(0.));
            }
            click(vcx, close);
            assert!(!drawn(vcx, "side"));
            assert!(drawn(vcx, open) && in_reach(vcx, "pane-reopen"));
            resize(vcx, 1440.);
            click(vcx, "pane-reopen");
            assert!(drawn(vcx, close), "{open}: open again");
            assert_eq!(width_of(vcx, "main"), Some(320.), "{open}: as dragged");
            pull(vcx, "shell-edge", (40., 0.));
            click(vcx, "sizes-reset");
            assert_eq!(width_of(vcx, "side"), Some(440.), "{open}: reset");
            assert_eq!(width_of(vcx, "main"), Some(1440. - nav - 440.));
            vcx.simulate_keystrokes("q");
            draw(vcx);
            assert!(!drawn(vcx, "side"), "{open}: q");
        }
        page.update(vcx, |p, cx| {
            p.set_mode(ViewMode::Board);
            p.changed(cx);
        });
        draw(vcx);
        click(vcx, "pane-reopen");
        pull(vcx, "side-edge", (-160., 0.));
        assert_eq!(width_of(vcx, "side"), Some(600.));
        assert_eq!(commands(&sent), [], "sizes and closing ask for nothing");
    }

    #[test]
    fn escape_takes_the_top_message_or_menu_alone_and_no_shortcut_loses_what_is_typed() {
        let (page, vcx, sent, _) = list(running(view(false)), Daemon::default());
        commands(&sent);
        click(vcx, "milestone-Hogswatch");
        type_in(vcx, "at-stop", "19");
        press_key(vcx, "q");
        assert!(drawn(vcx, "milestone-page"), "q is text in a field");
        page.update(vcx, |p, cx| {
            p.sent(Err("the Watch House is shut".into()));
            p.changed(cx);
        });
        draw(vcx);
        let typed = |vcx: &mut VisualTestContext| {
            vcx.read_entity(&page, |p, _| p.time_field("Hogswatch", Action::Stop).0)
        };
        let before = typed(vcx);
        assert!(drawn(vcx, "toast-close") && before.contains('q'));
        press_key(vcx, "escape");
        assert!(!drawn(vcx, "toast-close"), "Escape takes the message");
        assert_eq!(typed(vcx), before, "and leaves what is typed");
        click(vcx, "fold-Run");
        click(vcx, "fold-Run");
        assert_eq!(typed(vcx), before, "folding the card keeps it too");

        page.update(vcx, |p, cx| {
            p.sent(Ok("all is well".into()));
            p.changed(cx);
        });
        draw(vcx);
        click(vcx, "status-filter");
        let panel = |vcx: &mut VisualTestContext| drawn(vcx, "check-needs_you");
        assert!(panel(vcx));
        press_key(vcx, "q");
        assert!(drawn(vcx, "milestone-page"), "no key reaches under a menu");
        press_key(vcx, "escape");
        assert!(!panel(vcx) && drawn(vcx, "toast-close"), "the menu first");
        press_key(vcx, "escape");
        assert!(!drawn(vcx, "toast-close"), "then the message");
        press_key(vcx, "escape");
        assert!(drawn(vcx, "milestone-page"), "Escape closes no pane");

        click(vcx, "milestone-new-issue");
        type_into(vcx, "new-title", "Ring the bell");
        page.update(vcx, |p, cx| {
            p.sent(Ok("all is well".into()));
            p.changed(cx);
        });
        draw(vcx);
        press_key(vcx, "escape");
        assert!(!drawn(vcx, "toast-close") && drawn(vcx, "new-title"));
        click(vcx, "close-issue");
        assert!(!drawn(vcx, "new-title"));
        click(vcx, "new-issue-Hogswatch");
        let draft = vcx.read_entity(&page, |p, _| p.issue_draft().map(|d| d.title.clone()));
        assert_eq!(draft.as_deref(), Some("Ring the bell"), "the draft is kept");
        assert_eq!(commands(&sent), []);
    }

    #[test]
    fn enter_in_pause_at_sends_the_time() {
        let now = 1_795_879_800_000;
        let (page, vcx, sent, _) = list(running(view(false)), Daemon::default());
        vcx.update(|_, cx| {
            cx.set_global(temet_work_app::components::motion::clock::Clock::Fixed(now))
        });
        commands(&sent);
        click(vcx, "milestone-Hogswatch");
        assert!(
            drawn(vcx, "milestone-page"),
            "a click on the head shows its page"
        );
        assert!(
            drawn(vcx, "milestone-tracker"),
            "the milestone on its tracker"
        );
        let close = vcx
            .debug_bounds("milestone-close")
            .expect("its close button");
        let window = vcx.update(|w, _| w.viewport_size());
        assert!(
            close.right() <= window.width,
            "the links leave room for the close button"
        );
        type_in(vcx, "at-pause", "6pm");
        vcx.simulate_keystrokes("enter");
        draw(vcx);
        assert_eq!(commands(&sent), [], "what is no time sends nothing");
        let (typed, why) = vcx.read_entity(&page, |p, _| p.time_field("Hogswatch", Action::Pause));
        assert_eq!(typed.as_ref(), "6pm");
        assert!(why.is_some_and(|w| w.contains("hh:mm")), "the reason shows");
        type_in(vcx, "at-pause", "18:00");
        vcx.simulate_keystrokes("enter");
        draw(vcx);
        let at = temet_work_app::runs::parse_at("18:00", now).expect("a time");
        assert_eq!(commands(&sent), [pause(Some(1_795_888_800_000))]);
        assert_eq!(
            at, 1_795_888_800_000,
            "18:00 UTC, as the tests' zone has it"
        );
        type_in(vcx, "at-stop", "19");
        vcx.simulate_keystrokes("escape");
        draw(vcx);
        let (typed, _) = vcx.read_entity(&page, |p, _| p.time_field("Hogswatch", Action::Stop));
        assert_eq!(typed.as_ref(), "", "Escape clears the field");
        assert_eq!(commands(&sent), []);
    }
}

/// What the Stages card read, and whether its reads fail.
struct Reads {
    sent: Rc<RefCell<Vec<Command>>>,
    fail: Rc<std::cell::Cell<bool>>,
}

impl Reads {
    /// The names of the commands read, in order.
    fn names(&self) -> Vec<&'static str> {
        self.sent.borrow().iter().map(|c| c.name()).collect()
    }
}

/// The page on the Stages card's sample, ankh-morpork/watch, with its reads answered from the
/// sample and counted.
fn stages_page() -> (Entity<Project>, Reads, &'static mut VisualTestContext) {
    let cx = part_cx();
    let reads = Reads {
        sent: Rc::default(),
        fail: Rc::default(),
    };
    let (into, fail) = (reads.sent.clone(), reads.fail.clone());
    let page = cx.new(move |_| {
        let mut page = Project::new(sample::stages_project_view(), None);
        page.set_reader(move |command, _| {
            into.borrow_mut().push(command.clone());
            gpui::Task::ready(if fail.get() {
                Err("no answer within 5 s".into())
            } else {
                temet_work_app::sample::stages_answer(&command)
            })
        });
        page
    });
    cx.update(|cx| cx.set_reduce_motion(true));
    let root = page.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    draw(vcx);
    (page, reads, vcx)
}

/// A selector made at run time, as `debug_bounds` takes them.
fn named(selector: String) -> &'static str {
    Box::leak(selector.into_boxed_str())
}

#[test]
fn stages_card_reads_once_on_open_draws_a_row_per_stage_and_opening_rows_reads_nothing() {
    let (page, reads, vcx) = stages_page();
    assert!(
        reads.names().is_empty(),
        "nothing is read before a pane opens"
    );
    click(vcx, "issue-watch#14");
    assert_eq!(reads.names(), ["workflow", "steps"], "#14 keeps a workflow");
    for key in ["plan", "plan-review", "implement", "review", "merge"] {
        assert!(drawn(vcx, named(format!("stage-row-{key}"))), "{key}");
    }
    let open = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&page, |p, _| p.stage_open().map(|s| s.to_string()))
    };
    assert_eq!(
        open(vcx).as_deref(),
        Some("review"),
        "the stage at work opens"
    );
    assert!(drawn(vcx, "run-row-review-1"), "its second round's run");
    let details = vcx.read_entity(&page, |p, _| {
        p.stages_facts().expect("card").stages[3].runs[1]
            .details
            .clone()
    });
    let run = vcx.debug_bounds("run-row-review-1").expect("run");
    vcx.simulate_mouse_move(run.center(), None, Modifiers::none());
    draw(vcx);
    draw(vcx);
    assert!(drawn(vcx, named(format!("tooltip-{details}"))));

    click(vcx, "stage-row-plan");
    assert_eq!(open(vcx).as_deref(), Some("plan"));
    click(vcx, "stage-row-plan");
    assert_eq!(open(vcx), None, "a second click shuts it");
    let read = reads.names();
    click(vcx, "fold-Stages");
    assert!(!drawn(vcx, "stage-row-plan"), "folded to its head");
    click(vcx, "fold-Stages");
    assert!(drawn(vcx, "stage-row-plan") && reads.names() == read);
    click(vcx, "issue-watch#12");
    settle(vcx);
    assert_eq!(
        reads.names(),
        ["workflow", "steps", "workflow", "runs"],
        "#12 is the loop's"
    );
    for key in ["refining", "working", "fixing", "in_review", "merging"] {
        assert!(drawn(vcx, named(format!("stage-row-{key}"))), "{key}");
    }
    click(vcx, "stage-row-in_review");
    assert!(drawn(vcx, "run-row-in_review-1"), "both rounds");
    last_click(vcx, "run-note-in_review-0-4");
    assert_eq!(
        vcx.read_entity(&page, |p, _| p.toast().cloned()).as_deref(),
        Some("the notes of review"),
        "a note's click reads its stage's notes"
    );
    draw(vcx);
    click(vcx, "stages-view");
    assert!(drawn(vcx, "run-row-refining-0") && !drawn(vcx, "stage-row-refining"));
    assert_eq!(
        reads.names(),
        ["workflow", "steps", "workflow", "runs", "notes"],
        "opening and shutting reads nothing"
    );

    let sent = Rc::new(RefCell::new(Vec::<Command>::new()));
    let into = sent.clone();
    page.update(vcx, |p, cx| {
        let mut view = p.view().clone();
        let detail = view.details.get_mut("watch#12").expect("the issue");
        detail.start = Some(("merging".into(), None));
        detail.version = 9;
        p.set_view(Some(view));
        p.set_sender(move |command, _| {
            into.borrow_mut().push(command);
            gpui::Task::ready(Ok("started".into()))
        });
        p.set_side_width(Some(px(320.)));
        p.changed(cx);
    });
    draw(vcx);
    let side = vcx.debug_bounds("side").expect("the pane");
    for control in ["stages-view", "stages-start", "fold-Stages"] {
        let right = vcx.debug_bounds(control).expect(control).right();
        assert!(right <= side.right(), "{control} in the narrowest pane");
    }
    click(vcx, "fold-Stages");
    assert!(!drawn(vcx, "run-row-refining-0"), "folded to its head");
    let starts = || {
        let sent = sent.borrow();
        let starts = sent.iter();
        let starts = starts.filter(|c| matches!(c, Command::StartStage { .. }));
        starts.cloned().collect::<Vec<_>>()
    };
    assert_eq!(starts(), [], "folding starts nothing");
    click(vcx, "stages-start");
    let start = Command::StartStage {
        issue: IssueId::new("watch", "12"),
        stage: "merging".into(),
        guard: temet_work_view::version::Guard {
            expect: Some(temet_work_view::version::Version::Revision(9)),
            force: false,
        },
    };
    assert_eq!(starts(), [start], "Start works on a folded card, once");
    assert!(!drawn(vcx, "run-row-refining-0"), "which stays folded");
    page.update(vcx, |p, cx| {
        let mut view = p.view().clone();
        let detail = view.details.get_mut("watch#12").expect("the issue");
        detail.start = Some(("merging".into(), Some("the daemon is held".into())));
        p.set_view(Some(view));
        p.changed(cx);
    });
    draw(vcx);
    click(vcx, "stages-start");
    assert_eq!(starts().len(), 1, "a stage that can't start sends nothing");
}

#[test]
fn stages_switch_sends_set_workflow_turned_over_and_a_refusal_puts_it_back() {
    use temet_work_app::components::controls::workflow_switch::SwitchLook;
    let (page, _reads, vcx) = stages_page();
    let sent = sending(&page, vcx, Ok("kept"));
    click(vcx, "issue-watch#14");
    let look = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&page, |p, _| {
            p.stages_facts().and_then(|f| f.switch).map(|s| s.look)
        })
    };
    assert_eq!(look(vcx), Some(SwitchLook::Runs));
    click(vcx, "switch-watch#14");
    let kept = sample::stages_workflow();
    let first = match sent.borrow().as_slice() {
        [
            Command::SetWorkflow {
                issue,
                stages,
                runs,
                until,
                at_ms,
                expect,
                ..
            },
        ] => {
            assert_eq!(issue, &kept.issue);
            assert_eq!(stages, &kept.stages.as_ref().map(|s| s.to_values()));
            assert!(!runs && until.is_none(), "runs turned over");
            assert_eq!(*expect, Some(kept.at_ms), "expect is the at_ms read");
            assert!(*at_ms > kept.at_ms);
            *at_ms
        }
        other => panic!("sent {other:?}"),
    };
    assert_eq!(look(vcx), Some(SwitchLook::Waits));
    let sent = sending(&page, vcx, Err("the workflow changed since you read it"));
    last_click(vcx, "switch-watch#14");
    assert!(matches!(
        sent.borrow().as_slice(),
        [Command::SetWorkflow { runs: true, expect: Some(e), .. }] if *e == first
    ));
    let (toast, intent) = vcx.read_entity(&page, |p, _| (p.toast().cloned(), p.toast_intent()));
    assert_eq!(
        toast.as_deref(),
        Some("the workflow changed since you read it")
    );
    assert_eq!(intent, Some(Intent::Danger));
    assert_eq!(
        look(vcx),
        Some(SwitchLook::Waits),
        "the refusal puts it back"
    );
}

#[test]
fn stages_reads_again_only_on_a_change_once_a_second_and_a_failed_read_keeps_the_rows() {
    let (page, reads, vcx) = stages_page();
    click(vcx, "issue-watch#12");
    assert_eq!(reads.names().len(), 2);
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    draw(vcx);
    assert_eq!(reads.names().len(), 2, "an idle pane reads nothing");
    let change = |vcx: &mut VisualTestContext, at: u64| {
        vcx.update(|_, cx| {
            page.update(cx, |p, cx| {
                let mut view = p.view().clone();
                let detail = view.details.get_mut("watch#12").expect("#12");
                detail.card.updated_ms = Some(at);
                p.set_view(Some(view));
                p.apply(cx);
            })
        });
        draw(vcx);
    };
    change(vcx, 1);
    assert_eq!(
        reads.names().len(),
        4,
        "a change past the second reads at once"
    );
    for at in 2..5 {
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(100));
        change(vcx, at);
    }
    assert_eq!(
        reads.names().len(),
        4,
        "changes inside the second wait for its end"
    );
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(vcx);
    assert_eq!(reads.names().len(), 6, "three changes, one read");
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    reads.fail.set(true);
    change(vcx, 5);
    assert_eq!(reads.names().len(), 7, "the workflow read failed");
    let facts = vcx
        .read_entity(&page, |p, _| p.stages_facts())
        .expect("the card");
    assert_eq!(facts.stages.len(), 6, "the rows read before stay");
    assert_eq!(
        facts.problem.as_deref(),
        Some("Can't read the stages: no answer within 5 s")
    );
    assert!(drawn(vcx, "stages-problem") && drawn(vcx, "stage-row-refining"));
}

fn check_queued_stage_edits(
    page: &Entity<Project>,
    reads: &Reads,
    vcx: &mut VisualTestContext,
    held: &Rc<RefCell<Vec<Held>>>,
    mut wanted: Vec<serde_json::Value>,
) {
    let change = |vcx: &mut VisualTestContext, field: &str, text: &str, typed: bool| {
        vcx.update(|_, cx| {
            page.update(cx, |p, cx| {
                p.edit_stage("implement", field, text, typed, cx)
            })
        });
        vcx.run_until_parked();
    };
    for n in 0..3 {
        change(vcx, "brief", &format!("Count the patrols {n}"), true);
        vcx.executor()
            .advance_clock(std::time::Duration::from_millis(20));
    }
    vcx.executor()
        .advance_clock(std::time::Duration::from_millis(700));
    vcx.run_until_parked();
    assert_eq!(
        held.borrow().len(),
        1,
        "typing cannot start a second write in flight"
    );
    page.update(vcx, |p, cx| p.flip_workflow(cx));
    let Command::SetWorkflow { at_ms: at, .. } = answer(vcx, held, Ok("kept")) else {
        panic!("expected the picker save")
    };
    assert_eq!(held.borrow().len(), 1, "one write for the typing pause");
    let answer_text = serde_json::to_string(&temet_work_view::Reply::Applied {
        version: Version::Revision(at + 3),
        text: "saved".into(),
    })
    .unwrap();
    let second = answer(vcx, held, Ok(&answer_text));
    wanted[2]["brief"] = serde_json::json!("Count the patrols 2");
    assert!(
        matches!(second, Command::SetWorkflow { stages: Some(ref s), expect: Some(e), .. } if *s == wanted && e == at)
    );
    change(vcx, "model", "sonnet", false);
    let before = reads.names().len();
    answer(vcx, held, Err("the workflow changed since you read it"));
    vcx.run_until_parked();
    assert_eq!(&reads.names()[before..], ["follow"]);
    assert_eq!(
        vcx.read_entity(page, |p, _| p.toast_intent()),
        Some(Intent::Danger)
    );
    assert_eq!(
        vcx.read_entity(page, |p, _| p.toast().cloned()).as_deref(),
        Some("the workflow changed since you read it")
    );
    change(vcx, "model", "opus", false);
    let after_refusal = answer(vcx, held, Ok("kept"));
    assert!(
        matches!(after_refusal,
            Command::SetWorkflow { stages: Some(s), expect: Some(e), .. }
            if s == wanted && e == at + 3
        ),
        "a late reread cannot roll back a committed revision"
    );
    vcx.executor()
        .advance_clock(std::time::Duration::from_secs(5));
    vcx.run_until_parked();
    assert!(held.borrow().is_empty(), "idle sends nothing");
    click(vcx, "stage-row-review");
    let before = reads.names().len();
    for _ in 0..3 {
        click(vcx, "editor-watch#14-review-since");
    }
    assert_eq!(&reads.names()[before..], ["text"], "comparison reads once");
    assert!(drawn(vcx, "editor-watch#14-review-before"));
}

fn editor_snapshot(
    workflow: &temet_work_view::model::IssueWorkflow,
    inherited: bool,
    row: &str,
) -> temet_work_view::follow::Snapshot {
    use temet_work_view::follow::{Key, Snapshot};
    let mut snapshot = Snapshot::of(&sample::stages_view(), 1);
    let item = snapshot
        .items
        .get_mut(&Key::Detail(workflow.issue.to_string()))
        .unwrap();
    let mut wire = serde_json::to_value(&*item).unwrap();
    let detail = &mut wire["detail"];
    if row == "patrol" {
        detail["stages"] = serde_json::json!([{
            "stage":"patrol", "state":"working", "look":"working", "history":"working"
        }]);
    }
    let aliases = match row {
        "working" => serde_json::json!({"working": "implement"}),
        "patrol" => serde_json::json!({"working": "round"}),
        _ => serde_json::json!({}),
    };
    detail["editor"] = serde_json::json!({
        "workflow": workflow, "inherited": inherited, "aliases": aliases
    });
    *item = serde_json::from_value(wire).unwrap();
    snapshot
}

#[test]
fn stage_editor_saves_a_guarded_workflow_from_the_picker() {
    use serde_json::json;
    use std::time::Duration;
    use temet_work_view::Reply;
    use temet_work_view::model::WorkflowStages;

    for (case, row, inherited, planned, revision) in [
        ("saved", "implement", false, false, 35),
        (
            "planner",
            "implement",
            false,
            true,
            sample::stages_workflow().at_ms,
        ),
        ("project", "patrol", true, false, 0),
        ("built-in", "working", true, false, 0),
        ("cleared", "patrol", true, false, 47),
    ] {
        let mut base = sample::stages_workflow();
        base.at_ms = revision;
        base.planned = planned;
        base.runs = !inherited;
        base.until = (revision > 0).then(|| row.to_string());
        if inherited {
            base.issue = IssueId::new("watch", "12");
        }
        let index = if row == "patrol" {
            base.stages = Some(WorkflowStages::from_values(vec![
                json!({"name":"plan","brief":"Check the rota"}),
                json!({"name":"patrol","key":"round","checkout":"worktree","agent":"carrot","program":"claude","model":"sonnet","after":"plan","brief":"Check the lamps"}),
                json!({"name":"land","merge":"rebase","after":["patrol"]}),
            ]));
            1
        } else if case == "saved" {
            2
        } else {
            base.stages = Some(WorkflowStages::Checked(
                temet_work_view::flow::default_set().0.stages,
            ));
            if !inherited {
                let mut stages = base.stages.as_ref().unwrap().to_values();
                stages[2]["program"] = json!("claude");
                base.stages = Some(WorkflowStages::from_values(stages));
            }
            2
        };
        let snapshot = editor_snapshot(&base, inherited, row);
        let project = view_map::project_view(&snapshot.view(), None, sample::NOW_MS).unwrap();
        let (page, reads, vcx) = stages_page();
        let held = holding(&page, vcx);
        page.update(vcx, |p, cx| {
            p.set_view(Some(project));
            p.select(&base.issue.to_string().into());
            p.apply(cx);
        });
        if planned {
            draw(vcx);
            assert!(
                !drawn(vcx, "editor-watch#14-review-model"),
                "automatic opening has no editor"
            );
            click(vcx, "stage-row-implement");
        } else {
            page.update(vcx, |p, cx| {
                p.toggle_stage(&row.into());
                p.apply(cx);
            });
            draw(vcx);
        }
        let field = |name: &str| named(format!("editor-{}-{row}-{name}", base.issue));
        let before = reads.names().len();
        click(vcx, field("model-pick"));
        last_click(vcx, field("model-choice-1"));
        let mut wanted = base.stages.as_ref().unwrap().to_values();
        wanted[index]["model"] = json!("opus");
        assert!(
            matches!(held.borrow().as_slice(), [(
            Command::SetWorkflow { issue, stages: Some(stages), planned: false, force: false,
                expect: Some(expected), at_ms, runs, until }, _
        )] if issue == &base.issue && stages == &wanted && *expected == revision &&
            *at_ms > revision && *runs == base.runs && until == &base.until),
            "{case}"
        );
        if planned {
            check_queued_stage_edits(&page, &reads, vcx, &held, wanted);
            continue;
        }
        if case != "cleared" {
            answer(vcx, &held, Ok("kept"));
            vcx.executor().advance_clock(Duration::from_secs(2));
            vcx.run_until_parked();
            assert!(held.borrow().is_empty(), "{case}");
            assert_eq!(reads.names().len(), before, "{case}");
            if case == "project" {
                let undo = field("brief-undo");
                assert!(!drawn(vcx, undo), "nothing is typed yet");
                type_in(vcx, field("brief"), "Check the l");
                assert!(drawn(vcx, undo));
                vcx.simulate_keystrokes("escape");
                draw(vcx);
                assert!(!drawn(vcx, undo));
                let Command::SetWorkflow {
                    stages: Some(stages),
                    ..
                } = answer(vcx, &held, Ok("kept"))
                else {
                    panic!("the brief is put back")
                };
                assert_eq!(stages[index]["brief"], json!("Check the lamps"));
            }
            continue;
        }

        let refreshes = Rc::new(RefCell::new(Vec::new()));
        let into = refreshes.clone();
        page.update(vcx, |p, _| {
            p.set_reader(move |command, cx| {
                let (send, receive) = futures_channel::oneshot::channel();
                into.borrow_mut().push((command, send));
                cx.spawn(async move |_| receive.await.unwrap())
            })
        });
        draw(vcx);
        type_in(vcx, field("brief"), "Keep the lamps lit");
        answer(vcx, &held, Err("a newer workflow is kept"));
        assert_eq!(
            vcx.read_entity(&page, |p, _| p.toast_intent()),
            Some(Intent::Danger)
        );
        assert_eq!(
            vcx.read_entity(&page, |p, _| p.toast().cloned()).as_deref(),
            Some("a newer workflow is kept")
        );
        assert!(matches!(refreshes.borrow().as_slice(),
            [(Command::Follow { what: Followed::Issue(id) }, _)] if id == &base.issue));
        let mut fresh = base.clone();
        fresh.at_ms = 53;
        fresh.runs = true;
        wanted[index]["model"] = json!("sonnet");
        wanted[0]["brief"] = json!("Check with Carrot");
        fresh.stages = Some(WorkflowStages::from_values(wanted.clone()));
        let changes = editor_snapshot(&fresh, true, row).puts();
        refreshes
            .borrow_mut()
            .pop()
            .unwrap()
            .1
            .send(Ok(Reply::Changed {
                version: 2,
                changes,
            }))
            .unwrap();
        draw(vcx);
        vcx.executor().advance_clock(Duration::from_secs(2));
        draw(vcx);
        assert!(held.borrow().is_empty() && refreshes.borrow().is_empty());
        click(vcx, field("brief"));
        vcx.simulate_input("!");
        draw(vcx);
        vcx.executor().advance_clock(Duration::from_millis(699));
        vcx.run_until_parked();
        assert!(held.borrow().is_empty());
        vcx.executor().advance_clock(Duration::from_millis(1));
        vcx.run_until_parked();
        let applied = serde_json::to_string(&Reply::Applied {
            version: Version::Revision(78),
            text: "saved".into(),
        })
        .unwrap();
        let Command::SetWorkflow {
            stages: Some(saved),
            planned: false,
            expect: Some(53),
            runs: true,
            until,
            ..
        } = answer(vcx, &held, Ok(&applied))
        else {
            panic!("expected the refreshed revision")
        };
        assert_eq!(until, fresh.until);
        let typed = saved[index]["brief"].as_str().unwrap();
        assert_eq!(typed.replace('!', ""), "Keep the lamps lit");
        wanted[index]["brief"] = json!(typed);
        assert_eq!(saved, wanted);
        let stale = view_map::project_view(&snapshot.view(), None, sample::NOW_MS).unwrap();
        page.update(vcx, |p, cx| {
            p.set_view(Some(stale));
            p.apply(cx);
            p.edit_stage(row, "effort", "high", false, cx);
        });
        wanted[index]["effort"] = json!("high");
        assert!(
            matches!(answer(vcx, &held, Err("refused")), Command::SetWorkflow {
            stages: Some(s), expect: Some(78), ..
        } if s == wanted)
        );
        assert_eq!(refreshes.borrow().len(), 1);
        refreshes
            .borrow_mut()
            .pop()
            .unwrap()
            .1
            .send(Err("offline".into()))
            .unwrap();
        draw(vcx);
        assert!(vcx.read_entity(&page, |p, _| {
            p.stages_facts()
                .unwrap()
                .problem
                .unwrap()
                .contains("offline")
        }));
        vcx.executor().advance_clock(Duration::from_secs(2));
        draw(vcx);
        assert!(held.borrow().is_empty() && refreshes.borrow().is_empty());
    }
}

#[test]
fn issue_agents_read_only_the_open_active_screen_and_resume_with_a_toast() {
    let app = part_cx();
    app.update(|cx| cx.set_reduce_motion(true));
    let page = app.new(|_| Project::new(sample::agents_project_view(), Some("watch#14".into())));
    let reads = Rc::new(RefCell::new(Vec::new()));
    let sent = Rc::new(RefCell::new(Vec::new()));
    let read_calls = reads.clone();
    let send_calls = sent.clone();
    page.update(app, |p, cx| {
        p.set_reader(move |command, _| {
            if let Command::Screen { agent } = &command {
                read_calls.borrow_mut().push(agent.clone());
                return gpui::Task::ready(if read_calls.borrow().len() == 2 {
                    Err("pseudopolis is unavailable".into())
                } else {
                    Ok(temet_work_view::Reply::Done {
                        text: sample::AGENT_SCREEN.into(),
                    })
                });
            }
            gpui::Task::ready(sample::stages_answer(&command))
        });
        p.set_sender(move |command, _| {
            if let Some(reply) = pane_reply(&command) {
                return gpui::Task::ready(Ok(reply));
            }
            send_calls.borrow_mut().push(command);
            gpui::Task::ready(Err("carrot's session is unavailable".into()))
        });
        p.changed(cx);
    });
    let root = page.clone();
    let (_, cx) = app.add_window_view(move |window, cx| Root::new(root, window, cx));
    cx.update(|window, _| window.activate_window());
    draw(cx);
    assert!(reads.borrow().is_empty());
    let bounds = cx.debug_bounds("agent-go-vimes").unwrap();
    let viewport = cx.update(|w, _| w.viewport_size());
    assert!(
        bounds.bottom() <= viewport.height,
        "agent button is offscreen: {bounds:?}"
    );
    cx.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    draw(cx);
    click(cx, "agent-go-vimes");
    assert!(
        page.read_with(cx, |p, _| p.agent_pane().is_some()),
        "the click opens the agent pane"
    );
    assert_eq!(*reads.borrow(), [AgentId::new("vimes")]);
    assert!(cx.debug_bounds("agent-pane").is_some());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    page.read_with(cx, |p, _| {
        let pane = p.agent_pane().unwrap();
        assert_eq!(pane.screen.as_ref(), sample::AGENT_SCREEN);
        assert_eq!(pane.problem.as_deref(), Some("pseudopolis is unavailable"));
    });
    assert_eq!(reads.borrow().len(), 2);
    cx.deactivate_window();
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    assert_eq!(reads.borrow().len(), 2);
    cx.update(|window, _| window.activate_window());
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    assert_eq!(reads.borrow().len(), 3);
    click(cx, "agent-back");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    assert_eq!(reads.borrow().len(), 3);
    click(cx, "agent-go-vimes");
    assert_eq!(reads.borrow().len(), 4);
    click(cx, "agent-close");
    cx.executor()
        .advance_clock(std::time::Duration::from_secs(1));
    draw(cx);
    assert_eq!(reads.borrow().len(), 4);
    page.update(cx, |p, cx| {
        p.select(&"watch#14".into());
        p.changed(cx);
    });
    draw(cx);
    let carrot = cx.debug_bounds("agent-go-carrot").unwrap();
    cx.simulate_mouse_move(carrot.center(), None, Modifiers::none());
    draw(cx);
    click(cx, "agent-go-carrot");
    assert_eq!(
        *sent.borrow(),
        [Command::ResumeAgent {
            at: None,
            agent: AgentId::new("carrot")
        }]
    );
    page.read_with(cx, |p, _| {
        assert!(p.toast().unwrap().contains("carrot"));
        assert_eq!(p.toast_intent(), Some(Intent::Danger));
    });
}

#[test]
fn a_long_issue_folds_section_by_section_and_its_pane_closes_and_opens_again() {
    const ISSUE: &str = "ankh-morpork/watch#12";
    const CLOSE: &str = "pane-close-ankh-morpork/watch#12";
    let (page, vcx) = page();
    let sent = Rc::new(RefCell::new(Vec::<Command>::new()));
    let into = sent.clone();
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    page.update(vcx, |p, cx| {
        p.set_view(Some(sample::pane_project_view()));
        p.select(&ISSUE.into());
        p.set_sender(move |command, _| {
            into.borrow_mut().push(command.clone());
            gpui::Task::ready(sample::pane_answer(&command))
        });
        p.changed(cx);
    });
    vcx.simulate_resize(gpui::size(px(1440.), px(500.)));
    settle(vcx);
    let height = |vcx: &mut VisualTestContext, selector: &'static str| {
        let bounds = vcx.debug_bounds(selector).expect(selector);
        f32::from(bounds.size.height)
    };
    let folded = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&page, |p, _| {
            let all: Vec<String> = p.folded().iter().map(ToString::to_string).collect();
            all
        })
    };
    let scroll = vcx.debug_bounds("pane-scroll").expect("the pane").center();
    vcx.simulate_event(ScrollEvent {
        position: scroll,
        delta: ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
        ..Default::default()
    });
    draw(vcx);
    let head = vcx.debug_bounds("pane-head").expect("the head");
    let first = vcx.debug_bounds("fold-Agents").expect("a card's head");
    assert!(
        first.bottom() <= head.bottom(),
        "the first card is scrolled away: {:?} under {:?}",
        first.bottom(),
        head.bottom()
    );
    let close = vcx.debug_bounds(CLOSE).expect("the close button");
    assert!(
        close.top() >= px(0.) && close.bottom() < px(100.),
        "in sight"
    );

    vcx.simulate_resize(gpui::size(px(1440.), px(2600.)));
    draw(vcx);
    const PLAN: &str = "pane-card-Plan";
    const FILES: &str = "pane-card-Changed files";
    let (plan, files) = (height(vcx, PLAN), height(vcx, FILES));
    click(vcx, "fold-Changed files");
    let head = height(vcx, FILES);
    assert!(head < files && height(vcx, PLAN) == plan, "one alone");
    click(vcx, "fold-Plan");
    assert_eq!(height(vcx, PLAN), head, "only its head is left");
    press_key(vcx, "enter");
    assert_eq!(height(vcx, PLAN), plan, "Enter on it opens it");
    for section in ["Agents", "Description"] {
        click(vcx, named(format!("fold-{section}")));
    }
    assert_eq!(folded(vcx), ["Agents", "Changed files", "Description"]);
    page.update(vcx, |p, cx| {
        let mut view = p.view().clone();
        let detail = view.details.get_mut(ISSUE).expect("the issue");
        detail.updated_ms = Some(1);
        detail.notes.clear();
        detail.messages.clear();
        p.set_view(Some(view));
        p.changed(cx);
    });
    draw(vcx);
    assert!(vcx.debug_bounds("pane-card-Notes and messages").is_none());
    assert_eq!((folded(vcx).len(), height(vcx, FILES)), (3, head));
    assert_eq!(height(vcx, PLAN), plan, "news folds and opens nothing");
    let selected = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&page, |p, _| p.selected().map(ToString::to_string))
    };
    assert_eq!(selected(vcx).as_deref(), Some(ISSUE));

    click(vcx, "overturn-1");
    type_into(vcx, "overturn-1-reason", "Broad Way floods");
    click(vcx, "fold-Decisions");
    assert!(!drawn(vcx, "overturn-1-reason"));
    press_key(vcx, "q");
    assert_eq!(selected(vcx), None);
    assert!(vcx.read_entity(&page, |p, _| p.unsent()), "a reason waits");
    press_key(vcx, "enter");
    assert_eq!(
        selected(vcx).as_deref(),
        Some(ISSUE),
        "the keyboard is on Reopen"
    );
    assert_eq!(height(vcx, FILES), head, "as it was folded");
    click(vcx, CLOSE);
    assert_eq!(selected(vcx), None);
    click(vcx, "option-board");
    click(vcx, "card-ankh-morpork/watch#12");
    assert_eq!(selected(vcx).as_deref(), Some(ISSUE), "from the board");
    let acts = |command: &Command| {
        !matches!(
            command,
            Command::Issue { .. }
                | Command::Ci { .. }
                | Command::Change { .. }
                | Command::Timeline { .. }
                | Command::Records { .. }
                | Command::Repo { .. }
        )
    };
    let acted = sent.borrow().iter().filter(|c| acts(c)).count();
    assert_eq!(acted, 0, "closing and folding ask for nothing");
    click(vcx, "fold-Decisions");
    click(vcx, "overturn-1-confirm");
    assert_eq!(
        sent.borrow().iter().rfind(|c| acts(c)),
        Some(&Command::Overturn {
            decision: temet_work_view::ids::DecisionId(1),
            option: 2,
            reason: "Broad Way floods".into(),
        }),
        "what was typed outlives the fold and the close"
    );
}

/// An issue's pane alone, folding its sections as the page does, with a pull request as it was
/// read or, without a read, as given.
struct FoldingPane {
    read: bool,
    folded: std::collections::BTreeSet<gpui::SharedString>,
    others: usize,
}

impl gpui::Render for FoldingPane {
    fn render(&mut self, _: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        use temet_work_app::composites::issues::issue_pane::IssuePullRequest;
        use temet_work_app::composites::issues::pane_parts::Action;
        use temet_work_app::pane_reads::{PaneReads, ReadKind, ReadState};
        const ISSUE: &str = "ankh-morpork/watch#12";
        let view = sample::pane_project_view();
        let detail = view.details.get(ISSUE).expect("the issue").clone();
        let mut reads = PaneReads::default();
        if self.read {
            let ask = ReadKind::Ci.command(IssueId::parse(ISSUE).expect("an issue id"), None);
            let mut ci = ReadState::default();
            let answer = sample::pane_answer(&ask).expect("the checks");
            ci.value = serde_json::from_str(&answer).ok();
            reads.reads.insert(ReadKind::Ci, ci);
        }
        let pull = (!self.read).then_some(IssuePullRequest {
            number: 57,
            repo: None,
            merged: Some(false),
            branch: Some("night-route".into()),
            ci: None,
            ci_text: None,
            lines: Some((12, 3)),
            files: Some(2),
        });
        let this = cx.entity();
        div().w(px(440.)).child(
            IssuePane::new(ISSUE, "Light the night watch route")
                .decisions(detail.decisions.clone())
                .pull(pull)
                .folded(self.folded.clone())
                .content(
                    detail,
                    reads,
                    Rc::new(move |action, _, cx| {
                        this.update(cx, |pane, cx| {
                            match action {
                                Action::Fold(title) if pane.folded.remove(&title) => {}
                                Action::Fold(title) => _ = pane.folded.insert(title),
                                _ => pane.others += 1,
                            }
                            cx.notify();
                        });
                    }),
                ),
        )
    }
}

#[test]
fn the_pull_request_and_the_decisions_each_fold_alone_and_open_again() {
    const SECTIONS: [&str; 2] = ["Pull request", "Decisions"];
    for read in [true, false] {
        let cx = part_cx();
        cx.update(|cx| cx.set_reduce_motion(true));
        let pane = cx.new(|_| FoldingPane {
            read,
            folded: Default::default(),
            others: 0,
        });
        let root = pane.clone();
        let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
        draw(vcx);
        let heights = |vcx: &mut VisualTestContext| {
            SECTIONS.map(|section| {
                let card = named(format!("pane-card-{section}"));
                vcx.debug_bounds(card).expect(card).size.height
            })
        };
        let open = heights(vcx);
        for (n, section) in SECTIONS.into_iter().enumerate() {
            let toggle = named(format!("fold-{section}"));
            click(vcx, toggle);
            let folded =
                vcx.read_entity(&pane, |p, _| p.folded.iter().cloned().collect::<Vec<_>>());
            assert_eq!(folded, [section], "read {read}");
            let now = heights(vcx);
            assert!(now[n] < open[n], "{section}, read {read}: only its head");
            assert_eq!(now[1 - n], open[1 - n], "{section}, read {read}: alone");
            click(vcx, toggle);
            assert_eq!(heights(vcx), open, "{section}, read {read}: open again");
        }
        let others = vcx.read_entity(&pane, |p, _| p.others);
        assert_eq!(others, 0, "folding asks for nothing else");
    }
}

#[test]
fn a_section_folds_in_steps_that_a_second_press_turns_round_and_that_end() {
    use temet_work_app::components::motion::{clock::Clock, grow};
    const PLAN: &str = "pane-card-Plan";
    let (_, vcx) = page();
    let at = |vcx: &mut VisualTestContext, ms: u64| {
        vcx.update(|window, cx| {
            cx.set_global(Clock::Fixed(1_000_000 + ms));
            window.refresh();
        });
        draw(vcx);
    };
    let height = |vcx: &mut VisualTestContext| {
        let bounds = vcx.debug_bounds(PLAN).expect("the plan");
        f32::from(bounds.size.height)
    };
    vcx.simulate_resize(gpui::size(px(1440.), px(2600.)));
    at(vcx, 0);
    at(vcx, 5_000);
    let whole = height(vcx);
    click(vcx, "fold-Plan");
    assert_eq!(height(vcx), whole, "it starts from the height it has");
    at(vcx, 5_040);
    let part = height(vcx);
    assert!(part < whole, "it shrinks");
    press_key(vcx, "enter");
    assert_eq!(height(vcx), part, "a second press turns it round there");
    at(vcx, 6_000);
    assert_eq!(height(vcx), whole, "and it is whole again");
    click(vcx, "fold-Plan");
    at(vcx, 7_000);
    let head = height(vcx);
    assert!(head < part);
    let asked = grow::asked();
    at(vcx, 8_000);
    assert_eq!((height(vcx), grow::asked()), (head, asked), "still");
}

#[test]
fn a_pane_comes_and_goes_in_steps_that_hold_up_no_press() {
    let (page, vcx) = page();
    page.update(vcx, |p, cx| {
        p.set_mode(ViewMode::Board);
        p.changed(cx);
    });
    settle(vcx);
    let side = vcx.debug_bounds("side").expect("the pane");
    let cards = |vcx: &mut VisualTestContext| {
        let counts = vcx.read_entity(&page, |p, cx| p.part_counts(cx));
        let cards = counts.into_iter().filter(|(id, _)| id.contains("clacks#"));
        cards.map(|(id, n)| (id, n.renders)).collect::<Vec<_>>()
    };
    let selected = |vcx: &mut VisualTestContext| {
        vcx.read_entity(&page, |p, _| p.selected().map(ToString::to_string))
    };
    vcx.simulate_keystrokes("q");
    draw(vcx);
    settle(vcx);
    assert!(!drawn(vcx, "side") && !drawn(vcx, "side-leaving"));
    press_key(vcx, "enter");
    assert_eq!(
        selected(vcx).as_deref(),
        Some("clacks#212"),
        "opened by key"
    );
    assert_eq!(vcx.debug_bounds("side"), Some(side), "in its place at once");
    click(vcx, "pane-close-clacks#212");
    assert_eq!(selected(vcx), None, "its first frame takes a press");
    assert!(!drawn(vcx, "side") && drawn(vcx, "side-leaving"));
    let before = cards(vcx);
    assert!(!before.is_empty());
    for ms in [60, 90] {
        let step = std::time::Duration::from_millis(ms);
        vcx.executor().advance_clock(step);
        draw(vcx);
    }
    assert!(drawn(vcx, "side-leaving"), "it is still going");
    assert_eq!(cards(vcx), before, "no card is drawn again for it");
    let under = (205..230).map(|n| named(format!("card-clacks#{n}")));
    let under = under
        .filter_map(|card| vcx.debug_bounds(card))
        .find(|card| side.contains(&card.center()) && card.bottom() < px(850.))
        .expect("a card under the pane");
    vcx.simulate_click(under.center(), Modifiers::none());
    draw(vcx);
    let next = selected(vcx).expect("the board under it takes the press");
    assert!(drawn(vcx, "side") && !drawn(vcx, "side-leaving"));
    click(vcx, named(format!("pane-close-{next}")));
    assert_eq!(selected(vcx), None, "the next pane takes one at once too");
}

#[test]
fn pane_reads_are_once_per_version_throttled_and_retry_and_labels_are_local() {
    use temet_work_app::components::motion::clock::Clock;
    use temet_work_app::composites::issues::pane_parts::Action;
    use temet_work_app::pane_reads::ReadKind;
    let (page, vcx) = page();
    let sent = Rc::new(RefCell::new(Vec::<Command>::new()));
    let into = sent.clone();
    vcx.update(|_, cx| cx.set_global(Clock::Fixed(10_000)));
    page.update(vcx, |p, cx| {
        p.set_view(Some(sample::pane_project_view()));
        p.select(&"ankh-morpork/watch#12".into());
        p.set_sender(move |command, _| {
            let mut calls = into.borrow_mut();
            let reply = match &command {
                Command::Ci { .. } => Err("The forge refused CI".into()),
                Command::Write { id, .. } if !calls.contains(&command) => Ok(serde_json::json!({
                    "reply": "write", "id": id, "state": "pending"
                })
                .to_string()),
                _ => sample::pane_answer(&command),
            };
            calls.push(command);
            gpui::Task::ready(reply)
        });
        p.changed(cx);
    });
    draw(vcx);
    let counts = || {
        ReadKind::ALL.map(|kind| {
            sent.borrow()
                .iter()
                .filter(|c| {
                    std::mem::discriminant(*c)
                        == std::mem::discriminant(
                            &kind.command(IssueId::new("ankh-morpork/watch", "12"), None),
                        )
                })
                .count()
        })
    };
    assert_eq!(counts(), [1, 1, 1, 1]);
    assert!(vcx.debug_bounds("pane-retry-Ci").is_some());
    assert!(vcx.debug_bounds("pane-card-Changed files").is_some());
    assert!(vcx.debug_bounds("pane-card-Notes and messages").is_some());
    assert!(vcx.debug_bounds("tab-plan").is_none());
    for (now, version) in [(11_000, 1), (12_000, 2), (19_999, 3)] {
        vcx.update(|_, cx| cx.set_global(Clock::Fixed(now)));
        page.update(vcx, |p, cx| {
            let mut view = p.view().clone();
            view.details
                .get_mut("ankh-morpork/watch#12")
                .unwrap()
                .updated_ms = Some(version);
            p.set_view(Some(view));
            p.changed(cx);
        });
        draw(vcx);
        assert_eq!(counts(), [1, 1, 1, 1]);
    }
    vcx.update(|_, cx| cx.set_global(Clock::Fixed(20_000)));
    page.update(vcx, |p, cx| p.changed(cx));
    draw(vcx);
    assert_eq!(counts(), [2, 1, 2, 2], "a failed card waits for Try again");
    page.update(vcx, |p, cx| p.pane_action(Action::Retry(ReadKind::Ci), cx));
    draw(vcx);
    assert_eq!(counts(), [2, 2, 2, 2]);
    vcx.update(|_, cx| cx.set_global(Clock::Fixed(80_000)));
    page.update(vcx, |p, cx| p.changed(cx));
    draw(vcx);
    assert_eq!(counts(), [2, 2, 2, 2], "idle sends nothing");
    let repo_before = sent
        .borrow()
        .iter()
        .filter(|c| matches!(c, Command::Repo { .. }))
        .count();
    page.update(vcx, |p, cx| p.pane_action(Action::Picker, cx));
    draw(vcx);
    page.update(vcx, |p, cx| p.changed(cx));
    draw(vcx);
    assert_eq!(
        sent.borrow()
            .iter()
            .filter(|c| matches!(c, Command::Repo { .. }))
            .count(),
        repo_before + 1
    );
    page.update(vcx, |p, cx| {
        p.pane_action(Action::Label("inspection".into()), cx)
    });
    draw(vcx);
    let calls = sent.borrow();
    let writes: Vec<_> = calls
        .iter()
        .filter_map(|c| match c {
            Command::Write {
                write: temet_work_view::write::Write::Labels { labels, .. },
                guard,
                ..
            } => {
                assert_eq!(
                    guard.expect,
                    Some(temet_work_view::version::Version::Token(
                        "sample-repo-12".into()
                    ))
                );
                Some(labels)
            }
            _ => None,
        })
        .collect();
    assert_eq!(writes.len(), 1);
    assert_eq!(writes[0], &["area: Watch", "night shift", "inspection"]);
    drop(calls);
    let label_sends = || {
        sent.borrow()
            .iter()
            .filter(|c| matches!(c, Command::Write { .. }))
            .cloned()
            .collect::<Vec<_>>()
    };
    let original = label_sends().pop().unwrap();
    page.update(vcx, |p, cx| p.reconcile_label_write(cx));
    draw(vcx);
    assert_eq!(label_sends(), [original.clone(), original]);
    assert_eq!(
        sent.borrow()
            .iter()
            .filter(|c| matches!(c, Command::Repo { .. }))
            .count(),
        repo_before + 2,
        "the same-id terminal status refreshes the open picker"
    );
    page.update(vcx, |p, cx| p.reconcile_label_write(cx));
    draw(vcx);
    assert_eq!(label_sends().len(), 2, "nothing remains pending");
    page.update(vcx, |p, cx| {
        p.close();
        let mut view = p.view().clone();
        view.details.get_mut("ankh-morpork/watch#12").unwrap().pull = None;
        p.set_view(Some(view));
        p.select(&"ankh-morpork/watch#12".into());
        p.changed(cx);
    });
    draw(vcx);
    assert_eq!(
        counts(),
        [3, 2, 2, 3],
        "an issue without a pull reads only its text and activity"
    );
}

/// The pages across every project, on the sample's world as its daemon summarises it.
mod all_pages {
    use super::*;
    use temet_work_app::components::motion::clock::Clock;
    use temet_work_app::composites::navigation::side_nav::SideNavPlace;
    use temet_work_app::pages::part::Counts;
    use temet_work_app::pages::project::Screen;
    use temet_work_view::View;
    use temet_work_view::follow::{Following, Snapshot};

    const WATCH: &str = "ankh-morpork/watch";
    const WATCH_CARD: &str = "project-card-ankh-morpork/watch";

    /// The page, what it followed, sent and read, and its window.
    struct Every {
        page: Entity<Project>,
        follows: Follows,
        sent: Rc<RefCell<Vec<Command>>>,
        reads: Rc<RefCell<Vec<Command>>>,
        vcx: &'static mut VisualTestContext,
    }

    impl Every {
        /// The window as it opens: on every project, before the daemon's first answer.
        fn open() -> Self {
            let cx = part_cx();
            cx.update(|cx| {
                cx.set_global(Clock::Fixed(sample::NOW_MS));
                cx.set_reduce_motion(true);
            });
            let follows = Follows::default();
            let sent: Rc<RefCell<Vec<Command>>> = Rc::default();
            let reads: Rc<RefCell<Vec<Command>>> = Rc::default();
            let (told, asked, read) = (follows.clone(), sent.clone(), reads.clone());
            let page = cx.new(move |_| {
                let mut page = Project::blank(None);
                page.show_projects(None);
                page.set_follow(move |followed, on, _| told.borrow_mut().push((followed, on)));
                page.set_sender(move |command, _| {
                    asked.borrow_mut().push(command);
                    gpui::Task::ready(Err("not asked of the daemon here".into()))
                });
                page.set_reader(move |command, _| {
                    let screen = matches!(command, Command::Screen { .. });
                    read.borrow_mut().push(command);
                    gpui::Task::ready(if screen {
                        Ok(temet_work_view::Reply::Done {
                            text: sample::AGENT_SCREEN.into(),
                        })
                    } else {
                        Err("not asked of the daemon here".into())
                    })
                });
                page
            });
            let root = page.clone();
            let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
            vcx.update(|window, _| window.activate_window());
            let mut every = Self {
                page,
                follows,
                sent,
                reads,
                vcx,
            };
            every.hears(&sample::world(), sample::NOW_MS);
            every
        }

        /// Takes in the summary of `world` at `now`, as the window does for each change of the
        /// daemon and each minute, and draws until the page is still.
        fn hears(&mut self, world: &View, now: u64) {
            self.told(world, now);
            self.settle();
        }

        /// [`Every::hears`] in one frame.
        fn told(&mut self, world: &View, now: u64) {
            self.follows_and_is_told(world, now, &[]);
        }

        /// [`Every::told`] by a daemon that sends every open issue of `projects` too.
        fn follows_and_is_told(&mut self, world: &View, now: u64, projects: &[&str]) {
            let mut following = Following::default();
            for id in projects {
                following.follow(&project(id));
            }
            let mirror = Snapshot::of(world, 1).heard_by(&following);
            let view = mirror.view();
            self.page.update(self.vcx, |page, cx| {
                let path = std::path::Path::new("/run/user/1000/temet-work.sock");
                page.set_open_issues(view_map::open_issues(&mirror));
                view_map::show(page, Some(&view), None, path, now);
                page.follow_shown(cx);
                page.apply(cx);
            });
            draw(self.vcx);
        }

        fn settle(&mut self) {
            for _ in 0..3 {
                draw(self.vcx);
            }
        }

        fn followed(&self) -> Vec<(Followed, bool)> {
            std::mem::take(&mut *self.follows.borrow_mut())
        }

        fn counts(&mut self) -> std::collections::BTreeMap<String, Counts> {
            self.vcx.read_entity(&self.page, |p, cx| p.part_counts(cx))
        }

        /// The cards and the agents list whose facts changed, or that were drawn again, since
        /// `before`.
        fn redrawn(&mut self, before: &std::collections::BTreeMap<String, Counts>) -> Vec<String> {
            self.counts()
                .into_iter()
                .filter(|(id, _)| id.starts_with("card:") || id == "machines")
                .filter(|(id, now)| before.get(id) != Some(now))
                .map(|(id, _)| id)
                .collect()
        }

        fn shown(&mut self) -> (Screen, String, Option<String>) {
            self.vcx.read_entity(&self.page, |p, _| {
                (
                    p.screen().clone(),
                    p.view().project.to_string(),
                    p.selected().map(ToString::to_string),
                )
            })
        }
    }

    fn project(id: &str) -> Followed {
        Followed::Project(ProjectId::new(id))
    }

    fn cards(vcx: &mut VisualTestContext) -> [bool; 3] {
        [
            "project-card-ankh-morpork/guild",
            WATCH_CARD,
            "project-card-lancre/coven",
        ]
        .map(|card| drawn(vcx, card))
    }

    #[test]
    fn all_projects_clicks_open_a_project_and_an_issue() {
        let mut w = Every::open();
        let every = Screen::Projects { area: None };
        assert_eq!(w.shown().0, every);
        click(w.vcx, WATCH_CARD);
        assert_eq!(w.shown(), (Screen::Project, WATCH.into(), None));
        assert!(!drawn(w.vcx, WATCH_CARD), "the project is in its place");

        click(w.vcx, "all-projects");
        assert_eq!(w.shown().0, every);
        w.settle();
        click(w.vcx, "project-square-lancre/coven#7");
        let coven = "lancre/coven#7";
        assert_eq!(
            w.shown(),
            (Screen::Project, "lancre/coven".into(), Some(coven.into())),
            "a click on the square opens its issue, not the card's project alone"
        );
        assert!(drawn(w.vcx, "pane-close-lancre/coven#7"));

        click(w.vcx, "all-projects");
        w.settle();
        assert_eq!(cards(w.vcx), [true; 3]);
        click(w.vcx, "area-ankh-morpork");
        w.settle();
        assert_eq!(cards(w.vcx), [true, true, false], "the area's projects");
        click(w.vcx, "agent-refiner-5");
        assert_eq!(
            w.shown(),
            (
                Screen::Project,
                WATCH.into(),
                Some("ankh-morpork/watch#15".into())
            ),
            "SideNav opens an agent's issue from any page"
        );
    }

    #[test]
    fn a_projects_automatic_work_is_paused_and_started_from_its_card_its_head_and_its_menu() {
        let mut w = Every::open();
        let id = || ProjectId::new(WATCH);
        let pause = || Command::PauseProject { project: id() };
        let start = || Command::StartProject { project: id() };
        let sent = |w: &Every| std::mem::take(&mut *w.sent.borrow_mut());
        let card = "project-work-card-ankh-morpork/watch";
        let head = "project-work-head-ankh-morpork/watch";
        click(w.vcx, card);
        assert_eq!(sent(&w), [pause()]);
        assert_eq!(
            w.shown().0,
            Screen::Projects { area: None },
            "no page opens"
        );
        let refused = |w: &mut Every| w.vcx.read_entity(&w.page, |p, _| p.toast_intent());
        assert_eq!(refused(&mut w), Some(Intent::Danger));

        let mut world = sample::world();
        let paused = world.projects.iter_mut().find(|p| p.id == id());
        paused.expect("the watch").paused_since = Some(sample::NOW_MS);
        w.hears(&world, sample::NOW_MS);
        click(w.vcx, card);
        assert_eq!(sent(&w), [start()], "another client paused it");
        click(w.vcx, "project-ankh-morpork/watch-actions");
        last_click(w.vcx, "project-work-ankh-morpork/watch");
        assert_eq!(sent(&w), [start()]);

        click(w.vcx, WATCH_CARD);
        w.settle();
        sent(&w);
        click(w.vcx, head);
        assert_eq!(sent(&w), [start()]);
        w.hears(&sample::world(), sample::NOW_MS);
        click(w.vcx, head);
        assert_eq!(sent(&w), [pause()]);

        w.page.update(w.vcx, |p, _| {
            p.set_sender(|_, cx| cx.spawn(async |_| std::future::pending().await));
        });
        click(w.vcx, head);
        let pending = w.vcx.read_entity(&w.page, |p, _| {
            p.work_facts(&WATCH.into()).map(|f| f.pending)
        });
        assert_eq!(pending, Some(true), "its button is busy until the answer");
    }

    #[test]
    fn an_agent_row_opens_its_pane_and_reads_its_screen() {
        let mut w = Every::open();
        w.page.update(w.vcx, |p, cx| {
            p.show_agents();
            p.changed(cx);
        });
        w.settle();
        let screens = |w: &Every| w.reads.borrow().clone();
        assert!(screens(&w).is_empty());
        click(w.vcx, "agent-row-reviewer-7");
        let read = Command::Screen {
            agent: AgentId::new("reviewer-7"),
        };
        assert_eq!(screens(&w), std::slice::from_ref(&read));
        assert!(drawn(w.vcx, "agent-pane") && drawn(w.vcx, "terminal-screen"));
        assert!(!drawn(w.vcx, "agent-back"), "it came from no issue");
        click(w.vcx, "agent-row-reviewer-7");
        w.hears(&sample::world(), sample::NOW_MS);
        assert_eq!(screens(&w), [read], "the open agent is not read anew");
        assert!(drawn(w.vcx, "agent-pane"), "a daemon change keeps the pane");

        click(w.vcx, "agent-row-refiner-3");
        w.vcx
            .executor()
            .advance_clock(std::time::Duration::from_secs(2));
        draw(w.vcx);
        assert_eq!(screens(&w).len(), 1, "an ended agent has no screen");
        click(w.vcx, "agent-close");
        assert!(!drawn(w.vcx, "side"), "the list has its room at once");
        settle(w.vcx);
        assert!(!drawn(w.vcx, "agent-pane") && drawn(w.vcx, "agent-row-refiner-3"));
        assert!(w.followed().is_empty());

        click(w.vcx, "agent-row-reviewer-7");
        assert_eq!(screens(&w).len(), 2);
        let shown = w.shown().1;
        assert_eq!(
            shown, "ankh-morpork/guild",
            "the project mapped behind the page"
        );
        click(w.vcx, "project-ankh-morpork/guild");
        w.reads.borrow_mut().clear();
        w.vcx
            .executor()
            .advance_clock(std::time::Duration::from_secs(2));
        draw(w.vcx);
        assert!(
            screens(&w).is_empty(),
            "a project chosen ends the screen's reads"
        );
    }

    #[test]
    fn an_agents_pane_reads_and_stops_only_a_session_it_can_reach() {
        use futures_channel::oneshot;
        use temet_work_view::Reply;
        const ROW: &str = "agent-row-reviewer-7";
        let mut w = Every::open();
        let world = sample::world();
        w.page.update(w.vcx, |p, cx| {
            p.show_agents();
            p.changed(cx);
        });
        w.settle();
        click(w.vcx, ROW);
        let after_a_second = |w: &mut Every| {
            w.vcx
                .executor()
                .advance_clock(std::time::Duration::from_secs(1));
            w.settle();
            w.reads.borrow().len()
        };
        let controls = |w: &mut Every| {
            w.settle();
            (drawn(w.vcx, "agent-stop"), drawn(w.vcx, "terminal-screen"))
        };
        let problem = |w: &mut Every| {
            let pane = w.vcx.read_entity(&w.page, |p, _| p.agent_pane());
            pane.expect("the pane").problem.map(|why| why.to_string())
        };
        let only_shown = |w: &mut Every, why: Option<&'static str>| {
            w.page.update(w.vcx, |p, cx| {
                p.set_only_shown(why);
                p.changed(cx);
            });
        };
        let stopped = |w: &mut Every| {
            w.page.update(w.vcx, |p, cx| {
                p.stop_answered(&"reviewer-7".into(), Ok("stopping".into()));
                p.changed(cx);
            });
        };
        assert_eq!(w.reads.borrow().len(), 1);
        click(w.vcx, "agent-stop");
        assert_eq!(
            controls(&mut w),
            (true, true),
            "a refused stop can go again"
        );
        assert_eq!(after_a_second(&mut w), 2);

        let gone = Problem::NoSocket {
            path: "/run/user/1000/temet-work.sock".into(),
        };
        w.page.update(w.vcx, |p, cx| {
            let path = std::path::Path::new("/run/user/1000/temet-work.sock");
            view_map::show(p, Some(&world), Some(&gone), path, sample::NOW_MS);
            p.changed(cx);
        });
        assert_eq!(controls(&mut w), (false, true), "what was read stays");
        assert!(problem(&mut w).is_some_and(|why| why.contains("does not answer")));
        assert_eq!(after_a_second(&mut w), 2, "a daemon that is away");
        w.hears(&world, sample::NOW_MS);
        assert_eq!(controls(&mut w), (true, true));
        assert_eq!(after_a_second(&mut w), 3, "it answers again");

        click(w.vcx, "agent-close");
        w.settle();
        only_shown(&mut w, Some("too old to say"));
        click(w.vcx, ROW);
        assert_eq!(controls(&mut w), (false, false), "nothing is being read");
        assert_eq!(problem(&mut w).as_deref(), Some("too old to say"));
        assert_eq!(after_a_second(&mut w), 3, "a board that is only shown");
        only_shown(&mut w, None);
        assert_eq!(after_a_second(&mut w), 4);
        assert_eq!(controls(&mut w), (true, true));

        stopped(&mut w);
        assert_eq!(controls(&mut w), (false, true), "the last screen stays");
        w.hears(&world, sample::NOW_MS);
        assert_eq!(after_a_second(&mut w), 4, "a board from before the stop");
        assert_eq!(controls(&mut w), (false, true));
        click(w.vcx, "agent-close");
        w.settle();
        click(w.vcx, ROW);
        assert_eq!(controls(&mut w), (false, false), "opened again");
        assert_eq!(after_a_second(&mut w), 4);

        for run in ["patrol", "lamps"] {
            w.page.update(w.vcx, |p, cx| {
                p.set_run(Some(&Run::Named(run.into())));
                p.changed(cx);
            });
        }
        w.settle();
        click(w.vcx, ROW);
        assert_eq!(w.reads.borrow().len(), 5, "another run's agent");
        assert_eq!(controls(&mut w), (true, true));
        let asked = Rc::new(RefCell::new(None));
        let into = asked.clone();
        w.page.update(w.vcx, |p, _| {
            p.set_reader(move |_, cx| {
                let (answer, answered) = oneshot::channel::<Result<Reply, String>>();
                *into.borrow_mut() = Some(answer);
                cx.spawn(async move |_| {
                    answered
                        .await
                        .unwrap_or_else(|_| Err("the test dropped the answer".into()))
                })
            });
        });
        assert_eq!(after_a_second(&mut w), 5);
        let late = asked.borrow_mut().take().expect("a read on its way");
        stopped(&mut w);
        late.send(Err("no terminal is known".into()))
            .expect("the page waits for it");
        assert_eq!(controls(&mut w), (false, true));
        assert_eq!(problem(&mut w), None, "a late read changes nothing");
        after_a_second(&mut w);
        assert!(asked.borrow().is_none(), "and none follows it");
    }

    #[test]
    fn the_all_pages_follow_nothing_and_redraw_only_what_changed() {
        let mut w = Every::open();
        let mut world = sample::world();
        for agents in [false, true] {
            if agents {
                w.page.update(w.vcx, |p, cx| {
                    p.show_agents();
                    p.changed(cx);
                });
                w.settle();
            }
            let mut before = w.counts();
            w.settle();
            assert_eq!(w.redrawn(&before), [""; 0], "frames with no change");
            let title = format!("Ring the bell twice, agents {agents}");
            let issue = world
                .issues
                .iter_mut()
                .find(|i| i.id == "ankh-morpork/watch#12")
                .expect("in the world");
            issue.title = title;
            w.hears(&world, sample::NOW_MS);
            let card = ["card:project:ankh-morpork/watch"];
            let changed = w.redrawn(&before);
            assert_eq!(changed, if agents { &[][..] } else { &card[..] });
            before = w.counts();
            w.hears(&world, sample::NOW_MS + 60_000);
            let changed = w.redrawn(&before);
            assert_eq!(
                changed,
                if agents { &["machines"][..] } else { &[][..] },
                "a minute's tick moves the agents' times and no card"
            );
            w.hears(&world, sample::NOW_MS);
        }
        assert!(w.followed().is_empty(), "neither page follows anything");
        assert!(w.sent.borrow().is_empty() && w.reads.borrow().is_empty());

        w.page.update(w.vcx, |p, cx| {
            p.show_projects(None);
            p.changed(cx);
        });
        w.settle();
        for _ in 0..2 {
            click(w.vcx, WATCH_CARD);
            w.hears(&world, sample::NOW_MS);
            assert_eq!(w.followed(), [(project(WATCH), true)]);
            click(w.vcx, "all-projects");
            w.hears(&world, sample::NOW_MS);
            assert_eq!(w.followed(), [(project(WATCH), false)]);
        }
    }

    #[test]
    fn needs_you_and_next_open_their_issue_and_send_what_they_say() {
        let mut w = Every::open();
        let mut world = sample::world();
        for issue in &mut world.issues {
            issue.version = 9;
        }
        let agentless = "ankh-morpork/watch#14";
        world
            .agents
            .retain(|a| a.issue.as_deref() != Some(agentless));
        w.hears(&world, sample::NOW_MS);
        let (blocked, next) = ("ankh-morpork/watch#15", "ankh-morpork/watch#18");
        let stop = |world: &mut View, agent: Option<&str>| {
            let issue = world.issues.iter_mut().find(|i| i.id == blocked);
            issue.expect("in the world").stopped = agent.map(AgentId::new);
        };
        click(w.vcx, "work-ankh-morpork/watch#15");
        assert_eq!(
            w.shown().2,
            Some(blocked.into()),
            "the blocked agent's issue"
        );
        for screen in [Some("lancre"), None] {
            w.page.update(w.vcx, |p, cx| {
                p.show_projects(screen.map(Into::into));
                p.changed(cx);
            });
            w.settle();
            assert_eq!(drawn(w.vcx, "work-ankh-morpork/watch#18"), screen.is_none());
        }
        w.sent.borrow_mut().clear();
        click(w.vcx, "work-ankh-morpork/watch#18-act");
        stop(&mut world, Some("refiner-5"));
        w.hears(&world, sample::NOW_MS);
        click(w.vcx, "work-ankh-morpork/watch#15-act");
        click(w.vcx, "overturn-4");
        type_into(w.vcx, "overturn-4-reason", "The bridge floods");
        click(w.vcx, "overturn-4-confirm");
        w.settle();
        let id = |key: &str| IssueId::parse(key).expect("an id");
        let sent = std::mem::take(&mut *w.sent.borrow_mut());
        assert_eq!(
            sent,
            [
                Command::StartStage {
                    issue: id(next),
                    stage: "plan".into(),
                    guard: temet_work_view::version::Guard {
                        expect: Some(temet_work_view::version::Version::Revision(9)),
                        force: false,
                    },
                },
                Command::Start { issue: id(blocked) },
                Command::Overturn {
                    decision: temet_work_view::ids::DecisionId(4),
                    option: 2,
                    reason: "The bridge floods".into(),
                },
            ],
            "each button sends for its own issue alone"
        );
        assert!(
            drawn(w.vcx, "overturn-4-reason"),
            "a refusal keeps the draft"
        );
        w.page.update(w.vcx, |p, cx| {
            p.show_issue(&"ankh-morpork/watch".into(), &blocked.into());
            p.changed(cx);
        });
        w.hears(&world, sample::NOW_MS);
        assert!(!drawn(w.vcx, "overturn-4-reason"), "another issue has none");
        w.page.update(w.vcx, |p, cx| {
            p.show_issue(&WATCH.into(), &agentless.into());
            p.changed(cx);
        });
        w.follows_and_is_told(&world, sample::NOW_MS, &[WATCH]);
        w.settle();
        assert!(
            drawn(w.vcx, "overturn-4-reason"),
            "its own issue's pane has the one draft"
        );
        for screen in [Some("lancre"), None] {
            w.page.update(w.vcx, |p, cx| {
                p.show_projects(screen.map(Into::into));
                p.changed(cx);
            });
            w.settle();
            assert_eq!(drawn(w.vcx, "overturn-4-reason"), screen.is_none());
        }
        assert!(w.vcx.read_entity(&w.page, |p, _| p.unsent()));
        let overturns = |w: &Every| {
            let sent = std::mem::take(&mut *w.sent.borrow_mut());
            let sent = sent.into_iter();
            sent.filter(|c| matches!(c, Command::Overturn { .. }))
                .collect::<Vec<_>>()
        };
        assert_eq!(overturns(&w), [], "leaving and coming back sends none");
        w.vcx.simulate_resize(gpui::size(px(1440.), px(1600.)));
        w.settle();
        click(w.vcx, "overturn-4-confirm");
        w.settle();
        assert_eq!(overturns(&w), sent[2..], "what was typed goes once");

        world.held = true;
        w.hears(&world, sample::NOW_MS);
        click(w.vcx, "work-ankh-morpork/watch#18-act");
        assert!(
            w.sent.borrow().is_empty(),
            "nothing starts on a held daemon"
        );

        let run = |w: &mut Every, run: &Run| {
            w.page.update(w.vcx, |p, cx| {
                p.set_run(Some(run));
                p.changed(cx);
            });
            w.settle();
        };
        let held = |w: &mut Every| {
            let unsent = w.vcx.read_entity(&w.page, |p, _| p.unsent());
            (unsent, drawn(w.vcx, "overturn-4-reason"))
        };
        let press = |w: &mut Every, another: Option<&Run>| {
            let choice = OverturnChoice {
                option: "2".into(),
                reason: "The bridge floods".into(),
            };
            w.page.update(w.vcx, |p, cx| {
                if another.is_some() {
                    p.set_run(another);
                }
                p.overturn(&"ankh-morpork/watch#14".into(), &"4".into(), &choice, cx);
                p.start_issue(&next.into(), "plan", 9, cx);
                p.changed(cx);
            });
            w.settle();
            let sent = w.sent.borrow_mut().drain(..).count();
            let toast = w.vcx.read_entity(&w.page, |p, _| p.toast().cloned());
            (sent, toast.expect("a toast"))
        };
        run(&mut w, &Run::Named("patrol".into()));
        assert_eq!(held(&mut w), (true, true), "the first run lets nothing go");
        let (sent, toast) = press(&mut w, Some(&Run::Named("lamps".into())));
        assert_eq!((sent, toast.as_ref()), (0, STALE), "the last run's board");
        assert_eq!(held(&mut w), (false, false));
        assert_eq!(press(&mut w, None).0, 2, "this run's board is drawn");

        run(&mut w, &Run::Unnamed);
        click(w.vcx, "overturn-4");
        type_into(w.vcx, "overturn-4-reason", "The lamps are out");
        w.hears(&world, sample::NOW_MS);
        assert_eq!(held(&mut w), (true, true), "a change of the same board");
        let gone = Problem::NoSocket {
            path: "/run/user/1000/temet-work.sock".into(),
        };
        w.page.update(w.vcx, |p, cx| {
            let path = std::path::Path::new("/run/user/1000/temet-work.sock");
            view_map::show(p, Some(&world), Some(&gone), path, sample::NOW_MS);
            p.changed(cx);
        });
        w.settle();
        let (sent, toast) = press(&mut w, None);
        assert!(sent == 0 && toast.contains("too old to say"), "{toast}");
        assert_eq!(held(&mut w), (true, true), "it waits for the daemon");
        w.hears(&world, sample::NOW_MS);
        w.page.update(w.vcx, |p, cx| p.reconnected(cx));
        w.settle();
        assert_eq!(held(&mut w), (false, false), "it may be another run");
    }

    /// Whether the element is drawn in the window, above its lower edge.
    fn in_window(vcx: &mut VisualTestContext, selector: &'static str) -> bool {
        let window = vcx.update(|w, _| w.viewport_size());
        vcx.debug_bounds(selector)
            .is_some_and(|b| b.top() >= px(0.) && b.bottom() <= window.height)
    }

    /// Scrolls the open list of problems by its own wheel to `last`, and says whether that
    /// brought it into the list's area.
    fn reaches(vcx: &mut VisualTestContext, last: &'static str) -> bool {
        let area = vcx.debug_bounds("problems-list").expect("the list");
        assert!(area.size.height <= px(240.), "{:?}", area.size.height);
        vcx.simulate_event(ScrollEvent {
            position: area.center(),
            delta: ScrollDelta::Pixels(point(px(0.), px(-100_000.))),
            ..Default::default()
        });
        draw(vcx);
        let row = vcx.debug_bounds(last).expect(last);
        row.top() >= area.top() && row.bottom() <= area.bottom() + px(1.)
    }

    #[test]
    fn problems_are_a_count_until_asked_for_and_never_push_the_work_away() {
        const ISSUE: &str = "issue-ankh-morpork/watch#12";
        const OF_WATCH: &str = "problem-summary ankh-morpork/watch#1";
        const OF_GUILD: &str = "problem-summary ankh-morpork/guild#1";
        const OF_DAEMON: &str = "problem-tracker";
        const UNPLACED: &str = "problem-unheld worktree lamps-2 on ankh";
        let mut w = Every::open();
        let listed = |w: &mut Every| {
            w.vcx
                .read_entity(&w.page, |p, _| (p.problems().count(), p.problems_open()))
        };
        let asked = |w: &Every| (w.sent.borrow().len(), w.reads.borrow().len());
        assert!(!drawn(w.vcx, "problems-count"), "no problem, no count");
        let mut world = sample::world();
        sample::add_problems(&mut world);
        w.told(&world, sample::NOW_MS);
        assert_eq!(listed(&mut w), (97, false));
        assert!(in_window(w.vcx, WATCH_CARD) && !drawn(w.vcx, "problems-list"));
        click(w.vcx, "problems-count");
        let top = |w: &mut Every, row| w.vcx.debug_bounds(row).map(|b| b.top());
        let shared = "problem-issue summaries";
        assert!(
            top(&mut w, OF_DAEMON) < top(&mut w, UNPLACED),
            "what stops work first"
        );
        assert!(
            top(&mut w, UNPLACED) < top(&mut w, shared),
            "summaries last"
        );
        assert!(!drawn(w.vcx, OF_WATCH), "95 failed summaries are one row");
        click(w.vcx, shared);
        assert!(
            drawn(w.vcx, OF_WATCH) && drawn(w.vcx, OF_GUILD),
            "until it is pressed"
        );
        click(w.vcx, shared);
        assert!(!drawn(w.vcx, OF_WATCH));
        click(w.vcx, shared);
        assert!(reaches(w.vcx, "problem-summary ankh-morpork/watch#9"));
        assert!(
            in_window(w.vcx, WATCH_CARD),
            "the cards stay under the list"
        );
        assert!(!drawn(w.vcx, "problems-all"), "every problem is listed");
        let before = w.counts()["problems"];
        w.vcx
            .executor()
            .advance_clock(std::time::Duration::from_secs(60));
        w.told(&world, sample::NOW_MS);
        assert_eq!(w.counts()["problems"], before, "a frame draws no row again");
        assert_eq!(asked(&w), (0, 0), "an open list polls nothing");
        assert!(w.followed().is_empty());

        click(w.vcx, "project-ankh-morpork/watch");
        w.told(&world, sample::NOW_MS);
        assert_eq!(listed(&mut w), (61, false), "the watch's and the daemon's");
        assert!(in_window(w.vcx, ISSUE) && !drawn(w.vcx, "problems-list"));
        click(w.vcx, ISSUE);
        let place = w.vcx.debug_bounds(ISSUE);
        let before = asked(&w);
        w.followed();
        click(w.vcx, "problems-count");
        assert!(reaches(w.vcx, "problem-summary ankh-morpork/watch#9"));
        assert!(!drawn(w.vcx, OF_GUILD) && !drawn(w.vcx, UNPLACED));
        click(w.vcx, "problems-close");
        assert!(!drawn(w.vcx, "problems-list"));
        assert_eq!(w.vcx.debug_bounds(ISSUE), place, "the row is where it was");
        assert_eq!(w.shown().2.as_deref(), Some("ankh-morpork/watch#12"));
        assert_eq!(asked(&w), before, "the list asks the daemon for nothing");
        assert!(w.followed().is_empty());

        click(w.vcx, "problems-count");
        click(w.vcx, "project-ankh-morpork/guild");
        w.told(&world, sample::NOW_MS);
        assert_eq!(w.shown().1, "ankh-morpork/guild");
        assert_eq!(listed(&mut w), (36, false));
        assert!(in_window(w.vcx, "issue-ankh-morpork/guild#3"));
        assert!(!drawn(w.vcx, "problems-list"));
        w.page.update(w.vcx, |p, cx| {
            p.set_mode(ViewMode::Board);
            p.changed(cx);
        });
        draw(w.vcx);
        click(w.vcx, "problems-count");
        assert!(in_window(w.vcx, "card-ankh-morpork/guild#3"), "the board");
        assert!(drawn(w.vcx, OF_GUILD) && !drawn(w.vcx, OF_WATCH));
        click(w.vcx, "problems-all");
        assert_eq!(w.shown().0, Screen::Projects { area: None });
        assert_eq!(listed(&mut w), (97, true));
        for row in [OF_WATCH, OF_GUILD, OF_DAEMON, UNPLACED] {
            assert!(drawn(w.vcx, row), "{row}");
        }

        for (agents, count) in [(true, 97), (false, 96)] {
            w.page.update(w.vcx, |p, cx| {
                if agents {
                    p.show_agents();
                } else {
                    p.show_projects(Some("ankh-morpork".into()));
                }
                p.changed(cx);
            });
            draw(w.vcx);
            assert_eq!(listed(&mut w), (count, false), "agents {agents}");
            click(w.vcx, "problems-count");
            assert!(drawn(w.vcx, "problems-list"), "agents {agents}");
        }
    }

    #[test]
    fn the_problems_list_is_sized_by_drag_and_keys_and_leaves_the_work_in_sight() {
        let mut w = Every::open();
        let world = failing(&[("ankh-morpork/watch", 1..=20)]);
        w.told(&world, sample::NOW_MS);
        let rows = |w: &mut Every| {
            let bounds = w.vcx.debug_bounds("problems-list").expect("the list");
            f32::from(bounds.size.height)
        };
        let resize = |w: &mut Every, width: f32, height: f32| {
            w.vcx.simulate_resize(gpui::size(px(width), px(height)));
            w.settle();
        };
        for project in [None, Some("project-ankh-morpork/watch")] {
            resize(&mut w, 1440., 900.);
            if let Some(project) = project {
                click(w.vcx, project);
                w.told(&world, sample::NOW_MS);
                w.page.update(w.vcx, |p, cx| {
                    p.set_mode(ViewMode::Board);
                    p.changed(cx);
                });
            }
            asked(&mut w);
            click(w.vcx, "problems-count");
            if project.is_none() {
                click(w.vcx, "problem-issue summaries");
            }
            w.settle();
            assert_eq!(rows(&mut w), 240., "{project:?}");
            pull(w.vcx, "problems-edge", (0., 120.));
            w.settle();
            assert_eq!(rows(&mut w), 360., "{project:?}: dragged");
            press_key(w.vcx, "up");
            w.settle();
            assert_eq!(rows(&mut w), 344., "{project:?}: a key shortens");
            press_key(w.vcx, "down");
            press_key(w.vcx, "down");
            w.settle();
            assert_eq!(rows(&mut w), 376., "{project:?}: a key lengthens");
            pull(w.vcx, "problems-edge", (0., 3000.));
            w.settle();
            assert_eq!(rows(&mut w), 500., "{project:?}: the work stays in sight");
            for (width, height) in [(1440., 600.), (520., 600.)] {
                resize(&mut w, width, height);
                assert_eq!(rows(&mut w), 200., "{project:?}: {width} by {height}");
                for control in ["problems-close", "sizes-reset"] {
                    assert!(
                        in_window(w.vcx, control),
                        "{project:?}: {control} at {width}"
                    );
                    let right = w.vcx.debug_bounds(control).expect(control).right();
                    assert!(right <= px(width), "{project:?}: {control} at {width}");
                }
            }
            click(w.vcx, "sizes-reset");
            resize(&mut w, 1440., 900.);
            assert_eq!(rows(&mut w), 240., "{project:?}: reset");
            assert!(!drawn(w.vcx, "sizes-reset"));
            click(w.vcx, "problems-close");
            assert!(
                !asked(&mut w),
                "{project:?}: sizes ask the daemon for nothing"
            );
        }
    }

    #[test]
    fn a_list_left_with_no_problem_closes_and_a_later_one_is_only_counted() {
        let mut w = Every::open();
        let listed = |w: &mut Every| {
            w.vcx
                .read_entity(&w.page, |p, _| (p.problems().count(), p.problems_open()))
        };
        let tell = |w: &mut Every, names: &[&str]| {
            let mut world = sample::world();
            for name in names {
                world.problems.insert((*name).into(), "no oil".into());
            }
            w.told(&world, sample::NOW_MS);
        };
        let gone =
            |w: &mut Every| !drawn(w.vcx, "problems-list") && !w.counts().contains_key("problems");

        click(w.vcx, "project-ankh-morpork/guild");
        for (shown, unrelated, later) in [
            (
                "summary ankh-morpork/guild#1",
                "summary lancre/coven#7",
                "tracker",
            ),
            (
                "tracker",
                "unheld worktree lamps-2 on ankh",
                "merge ankh-morpork/guild#3",
            ),
        ] {
            tell(&mut w, &[shown]);
            assert_eq!(listed(&mut w), (1, false), "{shown}");
            click(w.vcx, "problems-count");
            assert!(drawn(w.vcx, "problems-list"), "{shown}");
            tell(&mut w, &[unrelated]);
            assert_eq!(listed(&mut w), (0, false), "{shown} went");
            assert!(gone(&mut w) && !drawn(w.vcx, "problems-count"), "{shown}");
            tell(&mut w, &[unrelated, later]);
            assert_eq!(listed(&mut w), (1, false), "{later} opens no list");
            assert!(gone(&mut w) && drawn(w.vcx, "problems-count"), "{later}");
        }

        tell(&mut w, &["summary ankh-morpork/guild#1"]);
        w.page.update(w.vcx, |p, cx| {
            p.show_projects(Some("ankh-morpork".into()));
            p.set_problems_open(true);
            p.move_nav_project(&"ankh-morpork/guild".into(), &SideNavPlace::default());
            p.changed(cx);
        });
        draw(w.vcx);
        assert_eq!(listed(&mut w), (0, false), "its project left the area");
        assert!(gone(&mut w));
        tell(&mut w, &["summary ankh-morpork/guild#1", "tracker"]);
        assert_eq!(listed(&mut w), (1, false));
        assert!(gone(&mut w));
    }

    /// The sample's world with a failed summary of each of these issues.
    fn failing(issues: &[(&str, std::ops::RangeInclusive<u32>)]) -> View {
        let mut world = sample::world();
        for (project, keys) in issues {
            for n in keys.clone() {
                let name = format!("summary {project}#{n}");
                world.problems.insert(name, "no oil".into());
            }
        }
        world
    }

    /// How many problems the page counts, how many more are cleared, and whether its list is open.
    fn tally(w: &mut Every) -> (usize, usize, bool) {
        w.vcx.read_entity(&w.page, |p, _| {
            let cleared = p.cleared_problems().count();
            (p.problems().count(), cleared, p.problems_open())
        })
    }

    /// Presses `selector`, takes in each of `worlds` while the button is down, and lets go there.
    fn press_through(w: &mut Every, selector: &'static str, worlds: &[&View]) {
        let at = w.vcx.debug_bounds(selector).expect(selector).center();
        let (button, none) = (gpui::MouseButton::Left, Modifiers::none());
        w.vcx.simulate_mouse_down(at, button, none);
        for world in worlds {
            w.told(world, sample::NOW_MS);
        }
        w.vcx.simulate_mouse_up(at, button, none);
        draw(w.vcx);
    }

    /// Whether the window sent, read or followed anything since it was last asked.
    fn asked(w: &mut Every) -> bool {
        let sent = std::mem::take(&mut *w.sent.borrow_mut()).len();
        let read = std::mem::take(&mut *w.reads.borrow_mut()).len();
        sent + read + w.followed().len() > 0
    }

    #[test]
    fn clear_on_a_row_takes_that_row_alone_and_show_cleared_finds_it() {
        const GUILD: &str = "ankh-morpork/guild";
        const ONE: &str = "problem-summary ankh-morpork/guild#1";
        const TWO: &str = "problem-summary ankh-morpork/guild#2";
        let mut w = Every::open();
        let world = failing(&[(GUILD, 1..=3)]);
        click(w.vcx, "project-ankh-morpork/guild");
        w.told(&world, sample::NOW_MS);
        click(w.vcx, "problems-count");
        let shown = w.shown();
        asked(&mut w);

        let before = w.counts()["header"];
        click(w.vcx, "clear-summary ankh-morpork/guild#1");
        assert_eq!(tally(&mut w), (2, 1, true));
        assert_eq!(w.counts()["header"].changes, before.changes + 1);
        assert!(!drawn(w.vcx, ONE) && drawn(w.vcx, TWO));
        w.told(&world, sample::NOW_MS + 60_000);
        assert_eq!(tally(&mut w), (2, 1, true), "a refresh keeps it cleared");

        click(w.vcx, "problems-cleared");
        assert!(drawn(w.vcx, ONE), "the cleared row is found again");
        assert!(!drawn(w.vcx, "clear-summary ankh-morpork/guild#1"));
        click(w.vcx, "problems-cleared");
        assert!(!drawn(w.vcx, ONE));

        let without = failing(&[(GUILD, 3..=3)]);
        press_through(
            &mut w,
            "clear-summary ankh-morpork/guild#2",
            &[&without, &world],
        );
        assert_eq!(
            tally(&mut w).0,
            3,
            "a press on a row that went and came back"
        );
        w.page.update(w.vcx, |p, cx| {
            let old: Vec<u64> = p.problems().map(|p| p.report).collect();
            let mut view = p.view().clone();
            let back = std::mem::take(&mut view.problems);
            p.set_view(Some(view.clone()));
            view.problems = back;
            p.set_view(Some(view));
            p.clear_problems(&old);
            p.set_problems_open(true);
            p.changed(cx);
        });
        draw(w.vcx);
        assert_eq!(tally(&mut w), (3, 0, true), "old reports clear nothing");

        click(w.vcx, "clear-summary ankh-morpork/guild#2");
        click(w.vcx, "clear-summary ankh-morpork/guild#3");
        assert!(!drawn(w.vcx, "problems-clear-all"), "one row has its own");
        click(w.vcx, "clear-summary ankh-morpork/guild#1");
        assert_eq!(tally(&mut w), (0, 3, false), "no row left closes the list");
        click(w.vcx, "problems-count");
        assert!(drawn(w.vcx, ONE) && drawn(w.vcx, TWO), "all cleared");
        assert_eq!(w.shown(), shown);
        assert!(!asked(&mut w), "clearing asks the daemon for nothing");
    }

    #[test]
    fn clear_all_clears_the_list_on_show_until_a_problem_is_new_or_back() {
        const GUILD: &str = "ankh-morpork/guild";
        let mut w = Every::open();
        let world = failing(&[(WATCH, 1..=60), (GUILD, 1..=35)]);
        let go = |w: &mut Every, to: &'static str, world: &View| {
            click(w.vcx, to);
            w.told(world, sample::NOW_MS);
        };
        go(&mut w, "project-ankh-morpork/watch", &world);
        click(w.vcx, "problems-count");
        asked(&mut w);
        let more = failing(&[(WATCH, 1..=61), (GUILD, 1..=35)]);
        press_through(&mut w, "problems-clear-all", &[&more]);
        assert_eq!(tally(&mut w), (61, 0, true), "one arrived under the press");
        w.told(&world, sample::NOW_MS);
        click(w.vcx, "problems-clear-all");
        assert_eq!(tally(&mut w), (0, 60, false));
        assert!(!asked(&mut w), "clearing asks the daemon for nothing");
        w.told(&more, sample::NOW_MS);
        assert_eq!(tally(&mut w), (1, 60, false), "a new one is counted");

        go(&mut w, "project-ankh-morpork/guild", &world);
        assert_eq!(tally(&mut w), (35, 0, false), "the other project's stay");
        go(&mut w, "project-ankh-morpork/watch", &world);
        assert_eq!(tally(&mut w), (0, 60, false), "and these stay cleared");

        let mut changed = failing(&[(WATCH, 2..=60), (GUILD, 1..=35)]);
        let other = "summary ankh-morpork/watch#2";
        changed.problems.insert(other.into(), "no wick".into());
        w.told(&changed, sample::NOW_MS);
        assert_eq!(tally(&mut w), (1, 58, false), "one changed, one recovered");
        w.told(&world, sample::NOW_MS);
        assert_eq!(tally(&mut w), (2, 58, false), "and is back");

        go(&mut w, "all-projects", &world);
        assert_eq!(tally(&mut w), (37, 58, false));
        w.told(&sample::world(), sample::NOW_MS);
        w.told(&world, sample::NOW_MS);
        assert_eq!(tally(&mut w), (95, 0, false), "all recovered and back");
        click(w.vcx, "problems-count");
        asked(&mut w);
        click(w.vcx, "clear-issue summaries");
        assert_eq!(tally(&mut w), (0, 95, false));
        assert!(!asked(&mut w), "clearing asks the daemon for nothing");
        click(w.vcx, "problems-count");
        click(w.vcx, "problem-issue summaries");
        assert!(drawn(w.vcx, "problem-summary ankh-morpork/guild#35"));

        let mut bare = world.clone();
        bare.projects.clear();
        w.told(&bare, sample::NOW_MS);
        w.told(&world, sample::NOW_MS);
        assert_eq!(tally(&mut w).1, 95, "a view with no project keeps them");
        bare.problems.clear();
        w.told(&bare, sample::NOW_MS);
        w.told(&world, sample::NOW_MS);
        assert_eq!(tally(&mut w), (95, 0, false), "and sees them recover");
    }

    /// The problem whose details are on show.
    fn details(w: &mut Every) -> Option<String> {
        let name = |p: &Project| p.problem_details().map(|p| p.name.to_string());
        let shown = w.vcx.read_entity(&w.page, |p, _| name(p));
        assert_eq!(drawn(w.vcx, "problem-diagnostic"), shown.is_some());
        shown
    }

    /// What the window sent or read since it was last asked, apart from the reads with which a
    /// project and an issue open.
    fn acted(w: &mut Every) -> Vec<Command> {
        let mut all = std::mem::take(&mut *w.sent.borrow_mut());
        all.append(&mut w.reads.borrow_mut());
        all.retain(|command| {
            !matches!(
                command,
                Command::Records { .. }
                    | Command::Repo { .. }
                    | Command::Issue { .. }
                    | Command::Workflow { .. }
                    | Command::Runs { .. }
                    | Command::Timeline { .. }
            )
        });
        all
    }

    /// Presses and lets go of `key`, `times` over.
    fn key(w: &mut Every, key: &'static str, times: usize) {
        for _ in 0..times {
            w.vcx.simulate_keystrokes(key);
            w.vcx.simulate_event(KeyUpEvent {
                keystroke: Keystroke::parse(key).expect("a key"),
            });
            draw(w.vcx);
        }
    }

    #[test]
    fn a_failed_summary_opens_its_own_projects_issue_when_the_issues_arrive() {
        const GUILD: &str = "ankh-morpork/guild";
        const COVEN: &str = "lancre/coven";
        const OF_WATCH: &str = "problem-summary ankh-morpork/watch#18";
        const OF_GUILD: &str = "problem-summary ankh-morpork/guild#18";
        const OF_COVEN: &str = "problem-summary lancre/coven#18";
        let mut world = failing(&[(WATCH, 18..=18), (GUILD, 18..=18), (COVEN, 18..=18)]);
        let idle = world.issues.iter_mut().find(|i| i.id.ends_with("guild#6"));
        idle.expect("in the world").id = format!("{GUILD}#18");
        let mut w = Every::open();
        w.told(&world, sample::NOW_MS);
        let from_all = |w: &mut Every, row: &'static str| {
            click(w.vcx, "all-projects");
            w.told(&world, sample::NOW_MS);
            click(w.vcx, "problems-count");
            w.followed();
            click(w.vcx, row);
        };
        let on = |project: &str, issue: Option<&str>| {
            let issue = issue.map(str::to_string);
            (Screen::Project, project.to_string(), issue)
        };

        from_all(&mut w, OF_WATCH);
        assert_eq!(w.shown(), on(WATCH, None), "its issues are not here yet");
        assert_eq!(w.followed(), [(project(WATCH), true)]);
        w.follows_and_is_told(&world, sample::NOW_MS, &[GUILD]);
        assert_eq!(w.shown(), on(WATCH, None), "the guild's #18 is not it");
        assert!(!drawn(w.vcx, "problem-diagnostic"));
        w.follows_and_is_told(&world, sample::NOW_MS, &[WATCH]);
        assert_eq!(w.shown(), on(WATCH, Some("ankh-morpork/watch#18")));
        assert!(drawn(w.vcx, "pane-close-ankh-morpork/watch#18"));
        let issue = Followed::Issue(IssueId::new(WATCH, "18"));
        assert_eq!(w.followed(), [(issue, true)]);

        from_all(&mut w, OF_GUILD);
        click(w.vcx, "project-ankh-morpork/watch");
        w.follows_and_is_told(&world, sample::NOW_MS, &[GUILD, WATCH]);
        assert_eq!(w.shown(), on(WATCH, None), "the person went elsewhere");
        click(w.vcx, "project-ankh-morpork/guild");
        w.follows_and_is_told(&world, sample::NOW_MS, &[GUILD]);
        click(w.vcx, "problems-count");
        click(w.vcx, OF_GUILD);
        assert_eq!(w.shown(), on(GUILD, Some("ankh-morpork/guild#18")));

        from_all(&mut w, OF_COVEN);
        assert_eq!((w.shown(), details(&mut w)), (on(COVEN, None), None));
        w.follows_and_is_told(&world, sample::NOW_MS, &[COVEN]);
        let closed = Some("summary lancre/coven#18".to_string());
        assert_eq!(w.shown(), on(COVEN, None), "a closed issue opens no pane");
        assert_eq!(details(&mut w), closed);
        assert!(!drawn(w.vcx, "problem-open"));
        key(&mut w, "escape", 1);
        assert_eq!(details(&mut w), None);
        key(&mut w, "enter", 1);
        assert!(drawn(w.vcx, OF_COVEN), "the focus is on the count");

        let mut none = world.clone();
        none.issues.retain(|i| !i.id.starts_with(COVEN));
        click(w.vcx, "all-projects");
        w.told(&none, sample::NOW_MS);
        click(w.vcx, "problems-count");
        click(w.vcx, OF_COVEN);
        assert_eq!(details(&mut w), closed, "a project with no open issue");
        assert_eq!(w.shown().0, Screen::Projects { area: None });
        key(&mut w, "escape", 1);
        let mut without = none.clone();
        without.problems.remove("summary lancre/coven#18");
        press_through(&mut w, OF_COVEN, &[&without, &none]);
        assert!(drawn(w.vcx, OF_COVEN));
        assert_eq!(
            details(&mut w),
            None,
            "a press on a row that went and is back"
        );
        assert_eq!(acted(&mut w), [], "opening a problem acts on nothing");
    }

    #[test]
    fn the_keyboard_opens_copies_and_clears_a_problem_and_keeps_its_place() {
        const GUILD: &str = "ankh-morpork/guild";
        const FLOW: &str = "ankh-morpork/guild's .temet/flow.toml at 5eed";
        const QUOTA: &str = "quota claude account lamps";
        const WHY: &str = "no usage left until 18:00\n  window: 5 h, 100% used";
        let mut world = sample::world();
        world
            .problems
            .insert(FLOW.into(), "stage sweep has no runtime".into());
        world.problems.insert(QUOTA.into(), WHY.into());
        let mut w = Every::open();
        let copied: Rc<RefCell<Vec<String>>> = Rc::default();
        let take = copied.clone();
        w.page.update(w.vcx, |p, _| {
            p.set_clipboard(move |text, _| take.borrow_mut().push(text.to_string()));
        });
        w.told(&world, sample::NOW_MS);
        asked(&mut w);
        click(w.vcx, "problems-count");

        const HEAD: usize = 2;
        key(&mut w, "tab", HEAD + 1);
        key(&mut w, "enter", 1);
        assert_eq!(details(&mut w).as_deref(), Some(QUOTA));
        assert!(!drawn(w.vcx, "problem-open"), "a quota has no place");
        key(&mut w, "tab", 1);
        key(&mut w, "enter", 1);
        assert_eq!(*copied.borrow(), [format!("{QUOTA}\n{WHY}")]);
        for to in ["tab", "shift-tab"] {
            key(&mut w, to, 3);
            key(&mut w, "enter", 1);
            assert_eq!(copied.borrow().len(), 2, "{to} stays in the dialog");
            assert_eq!(details(&mut w).as_deref(), Some(QUOTA), "{to}");
            copied.borrow_mut().pop();
        }
        let mut other = world.clone();
        other
            .problems
            .insert(QUOTA.into(), "no usage left until 19:00".into());
        w.told(&other, sample::NOW_MS);
        click(w.vcx, "problem-copy");
        assert_eq!(copied.borrow()[0], copied.borrow()[1], "as it was opened");
        key(&mut w, "escape", 1);
        assert_eq!(details(&mut w), None);
        key(&mut w, "space", 1);
        assert_eq!(details(&mut w).as_deref(), Some(QUOTA), "back on its row");
        key(&mut w, "escape", 1);
        key(&mut w, "tab", 1);
        key(&mut w, "enter", 1);
        assert_eq!(details(&mut w).as_deref(), Some(QUOTA), "its Details");
        click(w.vcx, "problem-details-close");
        key(&mut w, "tab", 1);
        assert_eq!(tally(&mut w), (2, 0, true));
        key(&mut w, "enter", 1);
        assert_eq!(tally(&mut w), (1, 1, true), "its Clear");
        assert_eq!(details(&mut w), None, "Clear opens nothing");
        assert!(!asked(&mut w), "none of it asks the daemon for anything");

        key(&mut w, "enter", 1);
        assert_eq!(w.shown(), (Screen::Project, GUILD.into(), None));
        assert_eq!(details(&mut w), None, "the project is its place");
        key(&mut w, "enter", 1);
        click(
            w.vcx,
            "problem-ankh-morpork/guild's .temet/flow.toml at 5eed",
        );
        assert_eq!(details(&mut w).as_deref(), Some(FLOW), "already there");
        assert!(!drawn(w.vcx, "problem-open"));
        key(&mut w, "escape", 1);
        key(&mut w, "enter", 1);
        assert_eq!(details(&mut w).as_deref(), Some(FLOW), "back on its row");
        assert_eq!(acted(&mut w), [], "opening a problem acts on nothing");
    }
}
