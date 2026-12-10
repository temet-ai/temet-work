//! MilestoneCard: a milestone as a CutPanel with a 36 px head, its work lines and its rows. A click
//! on the head folds or opens it; with no issue it is a 38 px card on one line.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, FontWeight, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};

use crate::components::feedback::progress_bar::ProgressBar;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::look::code;
use crate::components::nav::drag::{DropHook, DropLook, Hook, bounds_probe};
use crate::components::surfaces::cut_panel::CutPanel;
use crate::theme::{Hue, Intent, colour, text};

type OnFold = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct MilestoneCard {
    name: SharedString,
    words: SharedString,
    due: Option<SharedString>,
    done: usize,
    total: usize,
    progress: f32,
    folded: bool,
    empty: Option<SharedString>,
    on_fold: Option<OnFold>,
    drag: Option<Hook>,
    drops: Vec<DropHook>,
    lines: Vec<AnyElement>,
    children: Vec<AnyElement>,
}

impl MilestoneCard {
    /// The card of the milestone `name`.
    pub fn new(name: impl Into<SharedString>) -> Self {
        Self {
            name: name.into(),
            words: SharedString::default(),
            due: None,
            done: 0,
            total: 0,
            progress: 0.,
            folded: false,
            empty: None,
            on_fold: None,
            drag: None,
            drops: Vec::new(),
            lines: Vec::new(),
            children: Vec::new(),
        }
    }

    /// What its agents are at, such as `3 at work · 2 waiting`, `5 open` or `closed`.
    pub fn words(mut self, words: impl Into<SharedString>) -> Self {
        self.words = words.into();
        self
    }

    /// When it is due, such as 12 Dec.
    pub fn due(mut self, due: Option<SharedString>) -> Self {
        self.due = due;
        self
    }

    /// How many of its issues are done, of how many, and the share the bar fills.
    pub fn done(mut self, done: usize, total: usize, progress: f32) -> Self {
        self.done = done;
        self.total = total;
        self.progress = progress;
        self
    }

    pub fn folded(mut self, folded: bool) -> Self {
        self.folded = folded;
        self
    }

    /// Makes it the one-line card of a milestone with no issue to list, saying `empty`.
    pub fn empty(mut self, empty: Option<SharedString>) -> Self {
        self.empty = empty;
        self
    }

    /// Called when a click on the head folds or opens the card.
    pub fn on_fold(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_fold = Some(Rc::new(handler));
        self
    }

    /// Makes the head a drag source.
    pub fn drag(mut self, hook: Hook) -> Self {
        self.drag = Some(hook);
        self
    }

    /// The work list under the head: a WorkLine for each issue an agent works on.
    pub fn lines(mut self, lines: impl IntoIterator<Item = AnyElement>) -> Self {
        self.lines.extend(lines);
        self
    }

    /// Makes the card take a drop.
    pub(crate) fn drop(mut self, hook: DropHook) -> Self {
        self.drops.push(hook);
        self
    }
}

impl ParentElement for MilestoneCard {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for MilestoneCard {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let group = SharedString::from(format!("milestone-group-{}", self.name));
        let muted = colour::muted(cx);
        let accent = colour::hue(cx, Hue::Accent);
        let small = text::small(cx);
        let empty = self.empty.is_some();
        let box_of = |icon: IconName, shown: bool| {
            let el = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(18.))
                .text_color(muted)
                .child(Icon::new(icon));
            if shown {
                el
            } else {
                let group = group.clone();
                el.opacity(0.).group_hover(group, |s| s.opacity(1.))
            }
        };
        let title = div()
            .flex_none()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(text::section(cx))
            .child(self.name.clone());
        let figures = if empty {
            None
        } else {
            Some(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(muted)
                    .child(format!("{}/{}", self.done, self.total)),
            )
        };
        let mut head = div()
            .id(ElementId::Name(format!("milestone-{}", self.name).into()))
            .debug_selector({
                let name = self.name.clone();
                move || format!("milestone-{name}")
            })
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(8.))
            .pr(px(4.))
            .h(px(if empty { 38. } else { 36. }))
            .w_full()
            .cursor_pointer()
            .child(div().flex_none().size(px(16.)))
            .child(title);
        if let Some(empty) = &self.empty {
            head = head.child(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(accent)
                    .child(empty.clone()),
            );
        } else {
            head = head.child(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(accent)
                    .child(self.words.clone()),
            );
        }
        head = head.child(div().flex_1());
        if let Some(due) = &self.due {
            head = head.child(
                code(div(), cx)
                    .flex_none()
                    .text_size(small)
                    .text_color(muted)
                    .child(format!("due {due}")),
            );
        }
        head = head.children(figures).child(
            div().flex_none().w(px(64.)).h(px(4.)).child(
                ProgressBar::new()
                    .intent(Intent::Primary)
                    .value(self.progress),
            ),
        );
        head = head.child(box_of(IconName::Plus, self.folded));
        if !self.folded {
            head = head.child(box_of(IconName::Minus, false));
        }
        if let Some(fold) = self.on_fold {
            head = head.on_click(move |_, window, cx| fold(window, cx));
        }
        if let Some(drag) = self.drag {
            head = drag(head);
        }
        let bounds = Rc::new(std::cell::Cell::new(None));
        let mut inner = div()
            .id(ElementId::Name(
                format!("milestone-card-{}", self.name).into(),
            ))
            .debug_selector({
                let name = self.name.clone();
                move || format!("milestone-card-{name}")
            })
            .group(group.clone())
            .relative()
            .flex()
            .flex_col()
            .p(px(4.))
            .child(bounds_probe(bounds.clone()))
            .child(head);
        let rule = !self.lines.is_empty() && !self.children.is_empty();
        inner = inner.children(self.lines);
        if rule {
            inner = inner.child(div().h(px(1.)).mx(px(8.)).bg(accent.opacity(0.19)));
        }
        inner = inner.children(self.children);
        let wash = colour::selected_fill(cx);
        for drop in self.drops {
            inner = drop(
                inner,
                DropLook {
                    over: Rc::new(move |s| s.bg(wash)),
                    bounds: bounds.clone(),
                },
            );
        }
        CutPanel::new().child(inner)
    }
}
