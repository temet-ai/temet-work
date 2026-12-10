//! One item of a menu: its icon, its text and an optional muted label at the right; an item
//! with items of its own opens them as a submenu beside it, with a caret at its end.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, div, px,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::overlays::menu::menu_box;
use crate::theme::{colour, shape, size};

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// One item: its icon, its text, and either a click or items of its own.
#[derive(IntoElement)]
pub struct MenuItem {
    id: SharedString,
    text: SharedString,
    icon: Option<IconName>,
    label: Option<SharedString>,
    nowrap: bool,
    row: Option<(f32, f32)>,
    active: bool,
    items: Vec<MenuItem>,
    on_click: Option<OnClick>,
}

impl MenuItem {
    /// An item. `id` is its identity in the window, as React's `key`.
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
            icon: None,
            label: None,
            nowrap: false,
            row: None,
            active: false,
            items: Vec::new(),
            on_click: None,
        }
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Muted text at the right, as Blueprint's `labelElement`, such as the issue an agent is on.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// Keeps the item's text, such as an agent's name, on one line; the menu widens to it.
    pub fn nowrap(mut self, nowrap: bool) -> Self {
        self.nowrap = nowrap;
        self
    }

    /// A row of a set height with an icon of a set side, both in pixels, its content centred.
    pub fn row(mut self, height: f32, icon: f32) -> Self {
        self.row = Some((height, icon));
        self
    }

    /// Draws the hover ground, as the keyboard's choice has it.
    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// An item of its submenu.
    pub fn child(mut self, item: MenuItem) -> Self {
        self.items.push(item);
        self
    }

    pub fn children(mut self, items: impl IntoIterator<Item = MenuItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for MenuItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (pad_y, pad_x) = size::menu_item_pad(cx);
        let line = size::menu_item_line(cx);
        let muted = colour::muted(cx);
        let hover = colour::hover(cx);
        let submenu = !self.items.is_empty();
        let open = window.use_keyed_state(
            SharedString::from(format!("{}-submenu", self.id)),
            cx,
            |_, _| false,
        );
        let is_open = submenu && *open.read(cx);
        let row_size = self.row;
        let icon = self.icon.map(|icon| {
            let mark = match row_size {
                Some((_, side)) => Icon::new(icon).standard_at(px(side)),
                None => Icon::new(icon),
            };
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(line)
                .child(mark.color(muted))
        });
        let label = self
            .label
            .map(|label| div().flex_none().text_color(muted).child(label));
        let caret = submenu.then(|| {
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(line)
                .child(Icon::new(IconName::CaretRight).color(muted))
        });
        let selector = self.id.to_string();
        let mut row = div()
            .id(self.id.clone())
            .debug_selector(|| selector)
            .relative()
            .flex()
            .items_start()
            .gap(pad_x)
            .px(pad_x)
            .py(pad_y)
            .line_height(line)
            .rounded(shape::radius(cx))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .children(icon)
            .child({
                let text = div().flex_1().min_w_0().child(self.text);
                if self.nowrap {
                    text.whitespace_nowrap()
                } else {
                    text
                }
            })
            .children(label)
            .children(caret);
        if let Some((height, _)) = row_size {
            row = row.h(px(height)).items_center().py(gpui::Pixels::ZERO);
        }
        if is_open || self.active {
            row = row.bg(hover);
        }
        if submenu {
            let open = open.clone();
            row = row.on_click(move |_, _, cx| {
                open.update(cx, |open, cx| {
                    *open = !*open;
                    cx.notify();
                });
            });
        } else if let Some(handler) = self.on_click {
            row = row.on_click(move |event, window, cx| handler(event, window, cx));
        }
        if !is_open {
            return row.into_any_element();
        }
        let pad = size::menu_pad(cx);
        let items: Vec<AnyElement> = self
            .items
            .into_iter()
            .map(IntoElement::into_any_element)
            .collect();
        row.child(
            div().absolute().left_0().top(-pad).child(
                anchored()
                    .anchor(gpui::Anchor::TopRight)
                    .offset(gpui::point(-pad, gpui::Pixels::ZERO))
                    .child(menu_box(cx).occlude().children(items)),
            ),
        )
        .into_any_element()
    }
}
