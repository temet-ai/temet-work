//! ProjectHeading: a project in the navigation column: its tile, its name in capitals and a rule
//! in its colour, full on the project on screen (`shown`), then what a folded project holds, what
//! waits on the person and its fold. A click shows the project.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, relative,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::icon::IconName;
use crate::components::nav::drag::{
    DropHook, DropLook, Half, Hook, bounds_probe, drag_hook, drop_hook,
};
use crate::components::nav::fold_button::FoldButton;
use crate::components::nav::nav_note::NavNote;
use crate::components::nav::project_colour::ProjectColour;
use crate::components::nav::project_tile::ProjectTile;
use crate::components::nav::waiting_count::WaitingCount;
use crate::components::overlays::popover::Popover;
use crate::theme::{colour, shape, size, space, text};

/// The name takes at most this share of its row, so its
/// rule always shows.
const NAME_SHARE: f32 = 0.6;
/// The rule on the rest of the row: 45% of the project's colour, over transparent.
pub const RULE_FAINT: f32 = 45.;

/// The group a heading belongs to, which its revealed menu button shows on.
const HEADING_GROUP: &str = "tm-project-heading";
/// The menu button's opacity, hidden and shown.
const HIDDEN: f32 = 0.;
const SHOWN: f32 = 1.;

type OnClick = Rc<dyn Fn(&mut Window, &mut App)>;
/// Builds the menu's content, given what closes the menu once an item has done its work.
type MenuBuilder = Rc<dyn Fn(OnClick, &mut Window, &mut App) -> AnyElement>;

#[derive(IntoElement)]
pub struct ProjectHeading {
    id: SharedString,
    name: SharedString,
    colour: ProjectColour,
    letters: SharedString,
    icon: Option<IconName>,
    shown: bool,
    note: Option<SharedString>,
    waiting: usize,
    fold: Option<(bool, OnClick)>,
    menu: Option<MenuBuilder>,
    menu_open: bool,
    on_select: Option<OnClick>,
    drag: Option<Hook>,
    drop: Option<DropHook>,
}

impl ProjectHeading {
    /// The heading of the project `id`, named `name`, in `colour`, its tile showing `letters`.
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        colour: ProjectColour,
        letters: impl Into<SharedString>,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            colour,
            letters: letters.into(),
            icon: None,
            shown: false,
            note: None,
            waiting: 0,
            fold: None,
            menu: None,
            menu_open: false,
            on_select: None,
            drag: None,
            drop: None,
        }
    }

    /// The project's own logo for its tile, in place of its letters.
    pub fn icon(mut self, icon: Option<IconName>) -> Self {
        self.icon = icon;
        self
    }

    /// The project on screen: its rule full and its name in the text colour.
    pub fn shown(mut self, shown: bool) -> Self {
        self.shown = shown;
        self
    }

    /// Muted text after the rule, such as how many agents a folded project holds.
    pub fn note(mut self, note: Option<SharedString>) -> Self {
        self.note = note;
        self
    }

    /// How many things in the project wait on the person; shown when above 0.
    pub fn waiting(mut self, waiting: usize) -> Self {
        self.waiting = waiting;
        self
    }

    /// The fold at the row's end, with the project open or folded.
    pub fn fold(mut self, open: bool, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.fold = Some((open, Rc::new(handler)));
        self
    }

    /// The project's actions menu behind a button shown on the heading under the pointer and
    /// while the menu is open. `menu` builds its content while it is open, given what closes it.
    pub fn menu(
        mut self,
        menu: impl Fn(OnClick, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.menu = Some(Rc::new(menu));
        self
    }

    /// Opens the menu at first: for screenshots and tests.
    pub fn menu_open(mut self, open: bool) -> Self {
        self.menu_open = open;
        self
    }

    /// Called when the heading is clicked.
    pub fn on_select(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(handler));
        self
    }

    /// Lets the heading be dragged, carrying `value`, with the project's name at the pointer.
    pub fn drag<T: 'static>(mut self, value: T) -> Self {
        self.drag = Some(drag_hook(value, self.name.clone()));
        self
    }

    /// Takes a dragged `T` dropped on the heading, with the half it lands in: the heading takes
    /// the selected wash while one is over it.
    pub fn on_drop<T: 'static>(
        mut self,
        handler: impl Fn(&T, Half, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.drop = Some(drop_hook(handler));
        self
    }
}

impl RenderOnce for ProjectHeading {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (_, row_radius, _) = shape::nav_radii(cx);
        let n = self.colour.number();
        let rule = if self.shown {
            colour::project(cx, n)
        } else {
            colour::project_mixed(cx, n, RULE_FAINT)
        };
        let row_text = if self.shown {
            colour::text(cx)
        } else {
            colour::muted(cx)
        };
        let selector = format!("project-{}", self.id);
        let mut row = div()
            .id(ElementId::Name(selector.clone().into()))
            .debug_selector(|| selector)
            .flex()
            .flex_1()
            .self_stretch()
            .items_center()
            .gap(space::s3(cx))
            .min_w_0()
            .pl(space::s4(cx))
            .pr(space::s2(cx))
            .rounded(row_radius)
            .text_color(row_text)
            .cursor_pointer()
            .child(ProjectTile::new(self.colour, self.letters).icon(self.icon))
            .child(
                div()
                    .flex_none()
                    .max_w(relative(NAME_SHARE))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .font_family(text::code_family(cx))
                    .text_size(text::code(cx))
                    .font_weight(text::heading_weight(cx))
                    .child(self.name.to_uppercase()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(space::s5(cx))
                    .h(size::project_rule(cx))
                    .bg(rule),
            );
        if let Some(handler) = self.on_select {
            row = row.on_click(move |_, window, cx| handler(window, cx));
        }
        let fold: Option<AnyElement> = self.fold.map(|(open, handler)| {
            FoldButton::new(format!("fold-{}", self.id), open)
                .on_click(move |window, cx| handler(window, cx))
                .into_any_element()
        });
        let first_open = self.menu_open;
        let menu_state = window.use_keyed_state(
            ElementId::Name(format!("project-{}-menu-open", self.id).into()),
            cx,
            move |_, _| first_open,
        );
        let menu_open = self.menu.is_some() && *menu_state.read(cx);
        let actions = self.menu.map(|menu| {
            let toggle = menu_state.clone();
            let close = menu_state.clone();
            let dismiss: OnClick = Rc::new(move |_, cx| {
                close.update(cx, |open, cx| {
                    *open = false;
                    cx.notify();
                });
            });
            let mut popover =
                Popover::new(ElementId::Name(format!("project-{}-menu", self.id).into()))
                    .child(
                        Button::new(ElementId::Name(
                            format!("project-{}-actions", self.id).into(),
                        ))
                        .variant(Variant::Minimal)
                        .size(Size::Small)
                        .icon(IconName::More),
                    )
                    .is_open(menu_open)
                    .on_interaction(move |open, _, cx| {
                        toggle.update(cx, |state, cx| {
                            *state = open;
                            cx.notify();
                        });
                    });
            if menu_open {
                popover = popover.content(menu(dismiss, window, cx));
            }
            let area = div()
                .id(ElementId::Name(
                    format!("project-{}-menu-area", self.id).into(),
                ))
                .flex()
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(popover);
            if menu_open {
                area.opacity(SHOWN)
            } else {
                area.opacity(HIDDEN)
                    .group_hover(HEADING_GROUP, |style| style.opacity(SHOWN))
            }
        });
        let hover = colour::hover(cx);
        let wash = colour::selected_fill(cx);
        let bounds = Rc::new(Cell::new(None));
        let mut heading = div()
            .id(ElementId::Name(format!("heading-{}", self.id).into()))
            .group(HEADING_GROUP)
            .relative()
            .flex()
            .items_center()
            .gap(space::s1(cx))
            .min_h(size::nav_line(cx) + size::nav_row_pad(cx) * 2.)
            .mt(space::s2(cx))
            .pr(space::s1(cx))
            .rounded(row_radius)
            .hover(move |s| s.bg(hover))
            .child(bounds_probe(bounds.clone()))
            .child(row)
            .children(self.note.map(NavNote::new))
            .children(actions)
            .children(
                (self.waiting > 0)
                    .then(|| WaitingCount::new(format!("waiting-{}", self.id), self.waiting)),
            )
            .children(fold);
        if let Some(drag) = self.drag {
            heading = drag(heading);
        }
        if let Some(drop) = self.drop {
            heading = drop(
                heading,
                DropLook {
                    over: Rc::new(move |s| s.bg(wash)),
                    bounds,
                },
            );
        }
        heading
    }
}
