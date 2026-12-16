//! RunMenu: the menu a right click on a milestone's head opens: a strip of StageButtons for the
//! stages a run goes up to and the end, then Pause or Resume, Stop while it runs and New issue.
//! It takes Up, Down, Enter and Escape, and grows open on its height.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    ParentElement, Pixels, Point, RenderOnce, SharedString, Styled, Window, anchored, deferred,
    div, px,
};
use temet_work_view::milestone_run::RunState;
use temet_work_view::view::StageWord;

use crate::components::controls::stage_button::StageButton;
use crate::components::labels::icon::IconName;
use crate::components::labels::stage_tag::Stage;
use crate::components::motion::{Clip, steps};
use crate::components::overlays::menu::menu_box;
use crate::components::overlays::menu_divider::MenuDivider;
use crate::components::overlays::menu_item::MenuItem;
use crate::components::overlays::stack::{self, Layer};
use crate::runs::STOPS;

/// The menu's width.
pub const WIDTH: f32 = 268.;

/// What a line of the menu does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunPick {
    /// Runs the milestone up to a stage, or to the end for none.
    Until(Option<StageWord>),
    /// Pauses a milestone that runs, resumes one that is paused, runs one that is stopped.
    Toggle,
    /// Stops it.
    Stop,
    /// Starts a new issue in it.
    NewIssue,
}

/// The lines of the menu for a milestone in `state`, in the order Up and Down walk them.
pub fn picks(state: RunState) -> Vec<RunPick> {
    let mut picks: Vec<RunPick> = STOPS
        .iter()
        .map(|(word, _)| RunPick::Until(Some(*word)))
        .collect();
    picks.push(RunPick::Until(None));
    picks.push(RunPick::Toggle);
    if matches!(state, RunState::WithGroup | RunState::Running) {
        picks.push(RunPick::Stop);
    }
    picks.push(RunPick::NewIssue);
    picks
}

type OnPick = Rc<dyn Fn(RunPick, &mut Window, &mut App)>;
type OnHover = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;
type OnKey = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct RunMenu {
    state: RunState,
    at: Point<Pixels>,
    cursor: Option<usize>,
    opened: Instant,
    focus: FocusHandle,
    on_pick: Option<OnPick>,
    on_hover: Option<OnHover>,
    on_key: Option<OnKey>,
    on_close: Option<OnClose>,
}

impl RunMenu {
    /// The menu of a milestone in `state`, with its top left at `at`, opened at `opened`.
    pub fn new(state: RunState, at: Point<Pixels>, opened: Instant, focus: FocusHandle) -> Self {
        Self {
            state,
            at,
            cursor: None,
            opened,
            focus,
            on_pick: None,
            on_hover: None,
            on_key: None,
            on_close: None,
        }
    }

    /// The line the keyboard or the pointer is on, as an index into [`picks`].
    pub fn cursor(mut self, cursor: Option<usize>) -> Self {
        self.cursor = cursor;
        self
    }

    pub fn on_pick(mut self, handler: impl Fn(RunPick, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }

    /// Called with the line the pointer comes onto, or none when it leaves a stage button.
    pub fn on_hover(
        mut self,
        handler: impl Fn(Option<usize>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_hover = Some(Rc::new(handler));
        self
    }

    /// Called with the key of a key press in the menu: up, down, enter or escape.
    pub fn on_key(mut self, handler: impl Fn(&str, &mut Window, &mut App) + 'static) -> Self {
        self.on_key = Some(Rc::new(handler));
        self
    }

    /// Called when a press outside the menu asks to close it.
    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for RunMenu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let screen = window.viewport_size();
        let lines = picks(self.state);
        let strip = STOPS
            .iter()
            .map(|(word, stage)| (Some(*word), *stage, format!("Runs to {}", stage.name())))
            .chain([(None, Stage::Done, "Runs to the end".to_string())]);
        let on_pick = self.on_pick.clone();
        let on_hover = self.on_hover.clone();
        let strip = div().flex().items_center().children(strip.enumerate().map(
            |(i, (word, stage, tip))| {
                let name = match word {
                    Some(_) => stage.name().replace(' ', "-"),
                    None => "end".to_string(),
                };
                let mut button = StageButton::new(format!("run-to-{name}"), stage)
                    .tooltip(tip)
                    .active(self.cursor == Some(i));
                if let Some(handler) = on_hover.clone() {
                    button =
                        button.on_hover(move |on, window, cx| handler(on.then_some(i), window, cx));
                }
                if let Some(handler) = on_pick.clone() {
                    button = button
                        .on_click(move |window, cx| handler(RunPick::Until(word), window, cx));
                }
                button
            },
        ));
        let row = |id: &str, text: &str, icon: IconName, pick: RunPick, at: usize| {
            let mut item = MenuItem::new(id.to_string(), text.to_string())
                .icon(icon)
                .row(31., 14.)
                .active(self.cursor == Some(at));
            if let Some(handler) = self.on_pick.clone() {
                item = item.on_click(move |_, window, cx| handler(pick, window, cx));
            }
            item
        };
        let first = STOPS.len() + 1;
        let (toggle_text, toggle_icon) = match self.state {
            RunState::WithGroup | RunState::Running => ("Pause", IconName::Pause),
            RunState::Paused => ("Resume", IconName::Play),
            RunState::Stopped => ("Run", IconName::Play),
        };
        let mut at = first;
        let mut rows: Vec<AnyElement> = vec![
            row(
                "run-menu-toggle",
                toggle_text,
                toggle_icon,
                RunPick::Toggle,
                at,
            )
            .into_any_element(),
        ];
        at += 1;
        if lines.contains(&RunPick::Stop) {
            rows.push(
                row("run-menu-stop", "Stop", IconName::Stop, RunPick::Stop, at).into_any_element(),
            );
            at += 1;
        }
        rows.push(
            row(
                "run-menu-new-issue",
                "New issue",
                IconName::Add,
                RunPick::NewIssue,
                at,
            )
            .into_any_element(),
        );

        let mut menu = menu_box(cx)
            .id(SharedString::from("run-menu"))
            .debug_selector(|| "run-menu".to_string())
            .track_focus(&self.focus)
            .occlude()
            .w(px(WIDTH))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(strip)
            .child(MenuDivider)
            .children(rows);
        if let Some(handler) = self.on_key.clone() {
            menu = menu.on_key_down(move |event: &KeyDownEvent, window, cx| {
                let key = event.keystroke.key.as_str();
                if matches!(key, "up" | "down" | "enter" | "escape") {
                    cx.stop_propagation();
                    handler(key, window, cx);
                }
            });
        }
        let escape = self.on_close.clone();
        stack::hold("run-menu", Layer::Menu, escape, window, cx);
        let menu = Clip::playing(steps::UNFOLD, self.opened, menu, window, cx)
            .unwrap_or_else(|| div().into_any_element());
        let left = self.at.x.min(screen.width - px(WIDTH + 8.)).max(px(0.));
        let mut backdrop = div()
            .id(SharedString::from("run-menu-backdrop"))
            .occlude()
            .w(screen.width)
            .h(screen.height);
        if let Some(handler) = self.on_close {
            let right = handler.clone();
            backdrop = backdrop
                .on_mouse_down(MouseButton::Left, move |_, window, cx| handler(window, cx))
                .on_mouse_down(MouseButton::Right, move |_, window, cx| right(window, cx));
        }
        deferred(
            anchored()
                .position(Point::default())
                .child(backdrop.child(div().absolute().left(left).top(self.at.y).child(menu))),
        )
        .with_priority(4)
    }
}
