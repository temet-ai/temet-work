//! AppShell: temet-work's frame, a left column, the main column, an optional right pane and an
//! optional status row, each column scrolling on its own. `on_nav_width_change` lets the left
//! column be dragged or folded to the rail, and `side_over` lays the pane over the main column.

use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext, CursorStyle, FocusHandle, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, RenderOnce,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::look::{box_of, type_of};
use crate::components::surfaces::edge_drag::EdgeDrag;
use crate::theme::look::{self, State};
use crate::theme::{colour, size, space, text};

type OnWidth = Rc<dyn Fn(Pixels, &mut Window, &mut App)>;
type OnCollapsed = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// What the right column holds and how it holds it.
enum Side {
    /// Content the column pads and scrolls.
    Plain(AnyElement),
    /// A part that scrolls on its own, such as IssuePane: the column neither pads nor scrolls,
    /// ends where the part ends, no taller than the window, with an edge under it.
    Fit(AnyElement),
}

/// A child of the main column: one that keeps the width left of a pane lying over it, or one
/// that runs under the pane, such as the board.
enum Child {
    Narrow(AnyElement),
    Wide(AnyElement),
}

#[derive(IntoElement)]
pub struct AppShell {
    nav: AnyElement,
    nav_width: Option<Pixels>,
    nav_collapsed: bool,
    main_when_narrow: bool,
    on_nav_width_change: Option<OnWidth>,
    on_nav_collapsed_change: Option<OnCollapsed>,
    side: Option<Side>,
    side_over: bool,
    side_editor: bool,
    status: Option<AnyElement>,
    children: Vec<Child>,
}

impl AppShell {
    /// The frame, with `nav` in the left column: projects, groups and their agents.
    pub fn new(nav: impl IntoElement) -> Self {
        Self {
            nav: nav.into_any_element(),
            nav_width: None,
            nav_collapsed: false,
            main_when_narrow: false,
            on_nav_width_change: None,
            on_nav_collapsed_change: None,
            side: None,
            side_over: false,
            side_editor: false,
            status: None,
            children: Vec::new(),
        }
    }

    /// The left column's width as the person dragged it. Without it the column takes the theme's
    /// width for the window's width.
    pub fn nav_width(mut self, width: Option<Pixels>) -> Self {
        self.nav_width = width;
        self
    }

    /// The left column is the rail, `--tm-col-rail` wide; give the SideNav `collapsed` too.
    pub fn nav_collapsed(mut self, collapsed: bool) -> Self {
        self.nav_collapsed = collapsed;
        self
    }

    /// Gives the main column the whole of a narrow window.
    pub fn main_when_narrow(mut self, main: bool) -> Self {
        self.main_when_narrow = main;
        self
    }

    /// Called with the width as the person drags the left column's edge or moves it with the
    /// arrow keys, kept between `--tm-col-left-min` and `--tm-col-left-max`. Without it the edge
    /// does not move.
    pub fn on_nav_width_change(
        mut self,
        handler: impl Fn(Pixels, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_nav_width_change = Some(Rc::new(handler));
        self
    }

    /// Called with true when the edge is dragged under the narrowest width, and with false when
    /// the rail is dragged out past it.
    pub fn on_nav_collapsed_change(
        mut self,
        handler: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_nav_collapsed_change = Some(Rc::new(handler));
        self
    }

    /// A bar across the bottom of all three columns: a StatusBar.
    pub fn status(mut self, status: impl IntoElement) -> Self {
        self.status = Some(status.into_any_element());
        self
    }

    /// The right column: the selected item. The column pads it and scrolls it.
    pub fn side(mut self, side: impl IntoElement) -> Self {
        self.side = Some(Side::Plain(side.into_any_element()));
        self
    }

    /// The right column holding a part that scrolls on its own, such as IssuePane: the column
    /// ends where the part ends, capped at the window's height, with an edge under it.
    pub fn side_fit(mut self, side: impl IntoElement) -> Self {
        self.side = Some(Side::Fit(side.into_any_element()));
        self
    }

    /// Gives a stage editor room for settings beside its brief.
    pub fn side_editor(mut self, editor: bool) -> Self {
        self.side_editor = editor;
        self
    }

    /// Lays the pane over the right of the main column instead of giving it a column.
    pub fn side_over(mut self, over: bool) -> Self {
        self.side_over = over;
        self
    }

    /// A child of the main column that runs under a pane lying over it, such as a StageBoard.
    pub fn wide_child(mut self, child: impl IntoElement) -> Self {
        self.children.push(Child::Wide(child.into_any_element()));
        self
    }
}

impl ParentElement for AppShell {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children
            .extend(elements.into_iter().map(Child::Narrow));
    }
}

/// The width from which a pane lying over the main column leaves the other children the width
/// left of it: 1100 px.
const ROOM_BESIDE_PANE: f32 = 1100.;

/// Where the left column goes for the width the person `wanted`: `None`, the rail, under the
/// point between the rail and the narrowest width; else the width kept between the narrowest and
/// the widest, in whole pixels.
pub fn place(wanted: Pixels, rail: Pixels, min: Pixels, max: Pixels) -> Option<Pixels> {
    if wanted < (rail + min) / 2. {
        None
    } else {
        Some(wanted.round().clamp(min, max))
    }
}

/// Where a press on the edge started: the pointer's x and the column's width then.
#[derive(Clone, Copy, Default)]
struct EdgePress {
    x: Pixels,
    width: Pixels,
}

/// Puts the column where the person wants it, as [`place`] says, telling the page what changed.
#[derive(Clone)]
struct Placer {
    collapsed: bool,
    rail: Pixels,
    min: Pixels,
    max: Pixels,
    on_width: Option<OnWidth>,
    on_collapsed: Option<OnCollapsed>,
}

impl Placer {
    fn to(&self, wanted: Pixels, window: &mut Window, cx: &mut App) {
        let placed = place(wanted, self.rail, self.min, self.max);
        let fold = placed.is_none();
        if fold != self.collapsed
            && let Some(handler) = &self.on_collapsed
        {
            handler(fold, window, cx);
        }
        if let (Some(width), Some(handler)) = (placed, &self.on_width) {
            handler(width, window, cx);
        }
    }

    /// An arrow key on the edge: a step out or in; from the rail one step out opens the column at
    /// its narrowest, and from the narrowest one step in folds it.
    fn key(&self, right: bool, now: Pixels, step: Pixels, window: &mut Window, cx: &mut App) {
        if self.collapsed {
            if right {
                self.to(self.min, window, cx);
            }
        } else if !right && now - step < self.min {
            self.to(self.rail, window, cx);
        } else {
            self.to(if right { now + step } else { now - step }, window, cx);
        }
    }
}

impl RenderOnce for AppShell {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let rest = State::Rest;
        let shell = look::get(cx, "AppShell", "tm-shell tm-shell-side", rest);
        let nav = look::get(
            cx,
            "AppShell",
            "tm-shell tm-shell-col tm-shell-nav tm-shell-side",
            rest,
        );
        let main = look::get(
            cx,
            "AppShell",
            "tm-shell tm-shell-col tm-shell-main tm-shell-side",
            rest,
        );
        let pane = look::get(
            cx,
            "AppShell",
            "tm-shell tm-shell-col tm-shell-pane tm-shell-side",
            rest,
        );
        let width = window.viewport_size().width;
        let narrow = width < gpui::px(600.);
        if narrow && let Some(side) = self.side.take() {
            let body = match side {
                Side::Plain(el) => div()
                    .id("side-scroll")
                    .h_full()
                    .overflow_y_scroll()
                    .child(el)
                    .into_any_element(),
                Side::Fit(el) => div()
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .child(el)
                    .into_any_element(),
            };
            return type_of(div(), &shell)
                .size_full()
                .flex()
                .flex_col()
                .bg(shell.background)
                .font_family(text::family(cx))
                .line_height(text::line_height(cx))
                .child(
                    box_of(div(), &pane)
                        .debug_selector(|| "side".into())
                        .p(Pixels::ZERO)
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_hidden()
                        .child(body),
                )
                .children(self.status);
        }

        let nav_hidden = narrow && self.main_when_narrow;
        let left = if nav_hidden {
            Pixels::ZERO
        } else if self.nav_collapsed {
            size::col_rail(cx)
        } else {
            self.nav_width.unwrap_or_else(|| size::col_left(cx, width))
        };
        let right = if self.side_editor {
            size::stage_editor_width(cx).min(width)
        } else {
            size::col_right(cx, width)
        };
        let over = self.side_over && self.side.is_some();
        let content = width - left - main.padding.left - main.padding.right;
        let beside: Option<Pixels> =
            (over && width >= gpui::px(ROOM_BESIDE_PANE)).then(|| content - right);
        let children = self
            .children
            .into_iter()
            .map(|child| match (child, beside) {
                (Child::Narrow(el), Some(max)) => div().max_w(max).child(el).into_any_element(),
                (Child::Narrow(el) | Child::Wide(el), _) => el,
            });
        let side = self.side.map(|side| {
            let column = box_of(div().id("side"), &pane)
                .debug_selector(|| "side".to_string())
                .flex_none()
                .w(right);
            match side {
                Side::Plain(el) => column
                    .h_full()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(space::s5(cx)).child(el)),
                Side::Fit(el) => {
                    let mut column = column
                        .p(Pixels::ZERO)
                        .max_h_full()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .border_b(pane.border.left)
                        .child(div().flex().flex_col().min_h_0().child(el));
                    if let Some(edge) = pane.border_colour {
                        column = column.border_color(edge);
                    }
                    column
                }
            }
        });
        let (over_main, beside_main) = if over {
            (side.map(|column| column.absolute().top_0().right_0()), None)
        } else {
            (None, side)
        };
        let main_column = box_of(div().id("main"), &main)
            .debug_selector(|| "main".to_string())
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(space::s5(cx))
                    .children(children),
            );
        let resizable =
            self.on_nav_width_change.is_some() || self.on_nav_collapsed_change.is_some();
        let (min, max) = size::col_left_range(cx);
        let placer = Placer {
            collapsed: self.nav_collapsed,
            rail: size::col_rail(cx),
            min,
            max,
            on_width: self.on_nav_width_change,
            on_collapsed: self.on_nav_collapsed_change,
        };
        let press = window.use_keyed_state("shell-edge-press", cx, |_, _| EdgePress::default());
        let edge = (resizable && !nav_hidden).then(|| {
            let focus: FocusHandle = window
                .use_keyed_state("shell-edge-focus", cx, |_, cx| {
                    cx.focus_handle().tab_stop(true)
                })
                .read(cx)
                .clone();
            let grip = size::edge_grip(cx);
            let line = space::s1(cx);
            let step = space::s6(cx);
            let focus_colour = colour::focus(cx);
            let mut mark = div()
                .absolute()
                .top_0()
                .bottom_0()
                .left((grip - line) / 2.)
                .w(line)
                .group_hover("shell-edge", move |style| style.bg(focus_colour));
            if focus.is_focused(window) {
                mark = mark.bg(focus_colour);
            }
            let pressed = press.clone();
            let keys = placer.clone();
            div()
                .id("shell-edge")
                .debug_selector(|| "shell-edge".to_string())
                .group("shell-edge")
                .absolute()
                .top_0()
                .bottom_0()
                .left(left - grip / 2.)
                .w(grip)
                .cursor(CursorStyle::ResizeLeftRight)
                .track_focus(&focus)
                .child(mark)
                .on_mouse_down(MouseButton::Left, move |e: &MouseDownEvent, _, cx| {
                    pressed.update(cx, |p, _| {
                        *p = EdgePress {
                            x: e.position.x,
                            width: left,
                        }
                    });
                })
                .on_drag(EdgeDrag, |drag, _, _, cx| cx.new(|_| drag.clone()))
                .on_key_down(move |e: &KeyDownEvent, window, cx| {
                    let right = match e.keystroke.key.as_str() {
                        "right" => true,
                        "left" => false,
                        _ => return,
                    };
                    cx.stop_propagation();
                    keys.key(right, left, step, window, cx);
                })
        });
        let columns = div()
            .relative()
            .flex()
            .items_start()
            .flex_1()
            .min_h_0()
            .w_full()
            .on_drag_move::<EdgeDrag>(move |e, window, cx| {
                let from = *press.read(cx);
                placer.to(from.width + e.event.position.x - from.x, window, cx);
            })
            .children((!nav_hidden).then(|| {
                box_of(div().id("nav"), &nav)
                    .flex_none()
                    .w(left)
                    .h_full()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(space::s6(cx)).child(self.nav))
            }))
            .child(if over {
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(main_column)
                    .children(over_main)
                    .into_any_element()
            } else {
                main_column.into_any_element()
            })
            .children(beside_main)
            .children(edge);
        type_of(div(), &shell)
            .size_full()
            .flex()
            .flex_col()
            .bg(shell.background)
            .font_family(text::family(cx))
            .line_height(text::line_height(cx))
            .child(columns)
            .children(self.status)
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;

    use super::place;
    use crate::theme::{self, size};

    /// The rail and the range are the theme's, as the edge's own are.
    #[gpui::test]
    fn the_edge_keeps_the_column_in_range_and_folds_it_under_the_midpoint(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            for name in theme::names() {
                theme::apply(cx, name).expect("the theme applies");
                let rail = size::col_rail(cx);
                let (min, max) = size::col_left_range(cx);
                let midpoint = (rail + min) / 2.;
                let between = min + (max - min) / 3.;
                assert_eq!(
                    place(between, rail, min, max),
                    Some(between.round()),
                    "{name}: in range, in whole pixels"
                );
                assert_eq!(
                    place(max * 2., rail, min, max),
                    Some(max),
                    "{name}: past the widest"
                );
                assert_eq!(
                    place(midpoint, rail, min, max),
                    Some(min),
                    "{name}: at the midpoint, the narrowest"
                );
                assert_eq!(
                    place(midpoint * 0.99, rail, min, max),
                    None,
                    "{name}: under it, the rail"
                );
            }
        });
    }
}
