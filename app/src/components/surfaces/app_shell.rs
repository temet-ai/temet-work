//! AppShell: temet-work's frame, a left column, the main column, an optional right pane and an
//! optional status row, each column scrolling on its own. A person drags the left column's edge
//! and the pane's, and `side_over` lays the pane over the main column.

use std::rc::Rc;
use std::time::Instant;

use gpui::{
    AnyElement, App, Div, FocusHandle, InteractiveElement, IntoElement, ParentElement, Pixels,
    RenderOnce, Stateful, StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::look::{box_of, type_of};
use crate::components::motion::{self, Clip};
use crate::components::surfaces::edge_drag::{EdgeDrag, Grows};
use crate::theme::look::{self, Look, State};
use crate::theme::{size, space, text};

type OnWidth = Rc<dyn Fn(Pixels, &mut Window, &mut App)>;
type OnSide = Rc<dyn Fn(Option<Pixels>, &mut Window, &mut App)>;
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

/// A pane the person closed, on its way back to its edge: how wide it was drawn and since when
/// it goes.
pub struct Leaving {
    pub pane: AnyElement,
    pub width: Pixels,
    pub since: Instant,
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
    side_width: Option<Pixels>,
    side_focus: Option<FocusHandle>,
    side_leaving: Option<Leaving>,
    on_side_width_change: Option<OnSide>,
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
            side_width: None,
            side_focus: None,
            side_leaving: None,
            on_side_width_change: None,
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

    /// The pane's width as the person dragged it, drawn as [`side_place`] fits it in the window.
    /// Without it the pane takes the theme's width for the window's width.
    pub fn side_width(mut self, width: Option<Pixels>) -> Self {
        self.side_width = width;
        self
    }

    /// The focus the pane holds while the person is in it and in none of its controls.
    pub fn side_focus(mut self, focus: &FocusHandle) -> Self {
        self.side_focus = Some(focus.clone());
        self
    }

    /// The pane that was closed, drawn over the main column's right until it is gone, while the
    /// column under it has its whole width and takes every press. Not drawn beside a new pane.
    pub fn side_leaving(mut self, leaving: Option<Leaving>) -> Self {
        self.side_leaving = leaving;
        self
    }

    /// Called with the width as the person drags the pane's edge or moves it with the arrow
    /// keys, and with none by a double click on it. Without it the edge does not move.
    pub fn on_side_width_change(
        mut self,
        handler: impl Fn(Option<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_side_width_change = Some(Rc::new(handler));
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

/// Under this width the pane takes the whole window.
const NARROW: f32 = 600.;

/// The left column's width in a window this wide: the rail, or the width the person `wanted`.
pub fn nav_place(wanted: Option<Pixels>, collapsed: bool, window: Pixels, cx: &App) -> Pixels {
    if collapsed {
        size::col_rail(cx)
    } else {
        wanted.unwrap_or_else(|| size::col_left(cx, window))
    }
}

/// The pane's width for the width the person `wanted` in a window this wide, `left` of it the
/// left column's, and whether the pane covers the main column: it does where the two do not fit
/// side by side, and leaves the main column its least width otherwise.
pub fn side_place(
    wanted: Option<Pixels>,
    editor: bool,
    window: Pixels,
    left: Pixels,
    cx: &App,
) -> (Pixels, bool) {
    if window < gpui::px(NARROW) {
        return (window, true);
    }
    let (least, beside) = size::col_right_least(cx);
    let room = window - left;
    if room < least + beside {
        return (room, true);
    }
    let width = match wanted {
        None if editor => size::stage_editor_width(cx).min(room),
        None => size::col_right(cx, window).min(room - beside),
        Some(wanted) => wanted.round().clamp(least, room - beside),
    };
    (width, false)
}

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

/// The pane's column, holding `focus`.
fn focusable<E: InteractiveElement>(column: E, focus: &Option<FocusHandle>) -> E {
    match focus {
        Some(focus) => column.track_focus(focus),
        None => column,
    }
}

/// The pane's column, coming in from its edge when it `came` since the window opened.
fn arrive(
    came: Option<Instant>,
    column: impl IntoElement + Styled,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    match came {
        Some(since) => Clip::pane(false, since, column, window, cx),
        None => Some(column.into_any_element()),
    }
}

/// A column of `width` that ends where `el` ends, no taller than the window, with an edge under it.
fn fitted(column: Stateful<Div>, width: Pixels, pane: &Look, el: AnyElement) -> Stateful<Div> {
    let mut column = column
        .flex_none()
        .w(width)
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
        let has_side = self.side.is_some();
        let came = window.use_keyed_state("side-came", cx, |_, _| (has_side, None));
        if came.read(cx).0 != has_side {
            let since = has_side.then(|| motion::now(cx));
            came.update(cx, |came, _| *came = (has_side, since));
        }
        let came = came.read(cx).1;
        let width = window.viewport_size().width;
        let narrow = width < gpui::px(NARROW);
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
            let column = focusable(box_of(div(), &pane), &self.side_focus)
                .debug_selector(|| "side".into())
                .p(Pixels::ZERO)
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_hidden()
                .child(body);
            return type_of(div(), &shell)
                .size_full()
                .flex()
                .flex_col()
                .bg(shell.background)
                .font_family(text::family(cx))
                .line_height(text::line_height(cx))
                .children(arrive(came, column, window, cx))
                .children(self.status);
        }

        let nav_hidden = narrow && self.main_when_narrow;
        let left = if nav_hidden {
            Pixels::ZERO
        } else {
            nav_place(self.nav_width, self.nav_collapsed, width, cx)
        };
        let (right, covers) = side_place(self.side_width, self.side_editor, width, left, cx);
        let over = (self.side_over || covers) && self.side.is_some();
        let content = width - left - main.padding.left - main.padding.right;
        let beside: Option<Pixels> = (over && !covers).then(|| (content - right).max(Pixels::ZERO));
        let children = self
            .children
            .into_iter()
            .map(|child| match (child, beside) {
                (Child::Narrow(el), Some(max)) => div().max_w(max).child(el).into_any_element(),
                (Child::Narrow(el) | Child::Wide(el), _) => el,
            });
        let side = self.side.map(|side| {
            let column = focusable(box_of(div().id("side"), &pane), &self.side_focus)
                .debug_selector(|| "side".to_string())
                .flex_none()
                .w(right);
            match side {
                Side::Plain(el) => column
                    .h_full()
                    .overflow_y_scroll()
                    .child(div().flex().flex_col().gap(space::s5(cx)).child(el)),
                Side::Fit(el) => fitted(column, right, &pane, el),
            }
        });
        let leaving = self.side_leaving.filter(|_| !has_side).and_then(|left| {
            let column = box_of(div().id("side"), &pane).debug_selector(|| "side-leaving".into());
            let column = fitted(column, left.width, &pane, left.pane)
                .absolute()
                .top_0()
                .right_0();
            Clip::pane(true, left.since, column, window, cx)
        });
        let side = side.and_then(|column| {
            let column = if over {
                column.absolute().top_0().right_0().occlude()
            } else {
                column
            };
            arrive(came, column, window, cx)
        });
        let (over_main, beside_main) = if over { (side, None) } else { (None, side) };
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
        let step = space::s6(cx);
        let nav_edge = (resizable && !nav_hidden).then(|| {
            let keys = placer.clone();
            EdgeDrag::new("shell-edge", Grows::Right, left, move || left)
                .on_drag(move |wanted, window, cx| placer.to(wanted, window, cx))
                .on_step(move |more, window, cx| keys.key(more, left, step, window, cx))
        });
        let side_edge = self
            .on_side_width_change
            .filter(|_| has_side && !covers)
            .map(|change| {
                let (drag, reset, editor) = (change.clone(), change.clone(), self.side_editor);
                let fit =
                    move |wanted, cx: &App| side_place(Some(wanted), editor, width, left, cx).0;
                EdgeDrag::new("side-edge", Grows::Left, width - right, move || right)
                    .on_drag(move |wanted, window, cx| drag(Some(fit(wanted, cx)), window, cx))
                    .on_step(move |more, window, cx| {
                        let wanted = if more { right + step } else { right - step };
                        change(Some(fit(wanted, cx)), window, cx);
                    })
                    .on_reset(move |window, cx| reset(None, window, cx))
            });
        let columns = div()
            .relative()
            .flex()
            .items_start()
            .flex_1()
            .min_h_0()
            .w_full()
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
            .children(leaving)
            .children(nav_edge)
            .children(side_edge);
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

    use super::{place, side_place};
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
                let (least, beside) = size::col_right_least(cx);
                let window = gpui::px(1440.);
                let usual = size::col_right(cx, window);
                let most = window - min - beside;
                let pane = |wanted| side_place(wanted, false, window, min, cx);
                assert_eq!(pane(None), (usual, false), "{name}: the theme's width");
                assert_eq!(pane(Some(window)), (most, false), "{name}: the widest");
                assert_eq!(pane(Some(rail)), (least, false), "{name}: the narrowest");
                for (short, want) in [
                    (min + least + beside, (least, false)),
                    (min + least + beside - rail, (least + beside - rail, true)),
                ] {
                    let placed = side_place(Some(most), false, short, min, cx);
                    assert_eq!(placed, want, "{name}: a window {short:?} wide");
                }
            }
        });
    }
}
