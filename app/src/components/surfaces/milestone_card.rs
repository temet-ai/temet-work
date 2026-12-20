//! MilestoneCard: a milestone as a CutPanel with a 36 px head, its work lines and its rows. A click
//! on the head opens the milestone's page, the plus or minus in its box folds or opens the card and
//! a right click asks for its menu; with no issue it is a 38 px card on one line.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ElementId, FontWeight, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, RenderOnce, SharedString, StatefulInteractiveElement, Styled,
    Window, div, point, px,
};

use crate::components::feedback::progress_bar::ProgressBar;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::look::code;
use crate::components::nav::drag::{DropHook, DropLook, Hook, bounds_probe};
use crate::components::surfaces::cut_panel::CutPanel;
use crate::theme::{Hue, Intent, colour, text};

type OnFold = Rc<dyn Fn(&mut Window, &mut App)>;
type OnMenu = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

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
    run: Option<AnyElement>,
    preview: Option<(AnyElement, AnyElement)>,
    on_open: Option<OnFold>,
    on_fold: Option<OnFold>,
    on_new_issue: Option<OnFold>,
    on_menu: Option<OnMenu>,
    drag: Option<Hook>,
    drops: Vec<DropHook>,
    lines: Vec<AnyElement>,
    children: Vec<AnyElement>,
}

impl MilestoneCard {
    pub fn on_new_issue(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new_issue = Some(Rc::new(handler));
        self
    }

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
            run: None,
            preview: None,
            on_open: None,
            on_fold: None,
            on_new_issue: None,
            on_menu: None,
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

    /// The run button, in the 16 px place before the name.
    pub fn run(mut self, run: Option<AnyElement>) -> Self {
        self.run = run;
        self
    }

    /// Where a run would stop, drawn on the head: the stage squares after the figures that say
    /// what its agents are at, and the issue dots at the head's right.
    pub fn preview(mut self, preview: Option<(AnyElement, AnyElement)>) -> Self {
        self.preview = preview;
        self
    }

    /// Called when a click on the head opens the milestone's page.
    pub fn on_open(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }

    /// Called with where the menu opens (the pointer's x at the head's lower edge) when the head
    /// is right-clicked.
    pub fn on_menu(
        mut self,
        handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// Called when a click on the plus or minus folds or opens the card.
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
        let fold = self.on_fold.clone();
        let box_of = |icon: IconName, shown: bool| {
            let el = div()
                .id(ElementId::Name(format!("fold-{}", self.name).into()))
                .debug_selector({
                    let name = self.name.clone();
                    move || format!("fold-{name}")
                })
                .cursor_pointer()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(18.))
                .text_color(muted)
                .child(Icon::new(icon));
            let el = match fold.clone() {
                Some(fold) => el.on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    fold(window, cx)
                }),
                None => el,
            };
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
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .pl(px(8.))
            .pr(px(4.))
            .h(px(if empty { 38. } else { 36. }))
            .w_full()
            .cursor_pointer()
            .child(
                self.run
                    .unwrap_or_else(|| div().flex_none().size(px(16.)).into_any_element()),
            )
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
                    .min_w_0()
                    .truncate()
                    .text_size(small)
                    .text_color(colour::intent_text(cx, Intent::Primary))
                    .child(self.words.clone()),
            );
        }
        let (squares, dots) = self.preview.unzip();
        head = head.children(squares).child(div().flex_1()).children(dots);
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
        if let Some(add) = self.on_new_issue {
            let name = self.name.clone();
            head = head.child(
                div()
                    .id(SharedString::from(format!("new-issue-{name}")))
                    .debug_selector(move || format!("new-issue-{name}"))
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(22.))
                    .text_color(muted)
                    .cursor_pointer()
                    .hover(move |s| s.text_color(accent))
                    .child(Icon::new(IconName::Add).standard_at(px(12.)))
                    .on_click(move |_, w, cx| {
                        cx.stop_propagation();
                        add(w, cx);
                    }),
            );
        }
        head = head.child(box_of(IconName::Plus, self.folded));
        if !self.folded {
            head = head.child(box_of(IconName::Minus, false));
        }
        if let Some(open) = self.on_open {
            head = head.on_click(move |_, window, cx| open(window, cx));
        }
        let head_bounds: Rc<std::cell::Cell<Option<Bounds<Pixels>>>> = Rc::default();
        head = head.child(bounds_probe(head_bounds.clone()));
        if let Some(menu) = self.on_menu {
            head = head.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                let below = head_bounds
                    .get()
                    .map_or(event.position.y, |bounds| bounds.bottom());
                menu(point(event.position.x, below), window, cx);
            });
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
