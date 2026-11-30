//! TableRow: a row of an HTMLTable that can be the selected one, drawn as an accent wash with a
//! line above and below. This file also holds the row's cells, `Th` and `Td`.

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    div, font,
};

use crate::components::labels::text::{TextRole, in_role};
use crate::components::look::{baseline, below_baseline, code, padded, type_of};
use crate::theme::look::{self, Look, State};
use crate::theme::{size, space, text};

/// A head cell, `<th>`: a column's head over the rows, or a group row's head across them.
pub struct Th {
    pub(crate) content: Content,
}

impl Th {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            content: Content::Text(text.into()),
        }
    }

    /// A head holding an element, such as a group row's stage and count.
    pub fn element(element: impl IntoElement) -> Self {
        Self {
            content: Content::Element(element.into_any_element()),
        }
    }
}

/// What an issue table's cell holds, which sets how its text draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellKind {
    /// An issue's key in the code face, cut short with an ellipsis when the column is narrower
    /// than [`key_width`].
    Key,
    /// An issue's title: up to two lines, then an ellipsis.
    Title,
    /// An issue's agent or last change, quiet.
    Quiet,
}

/// A cell, `<td>`: text, or an element such as a StageTag.
pub struct Td {
    content: Content,
    kind: Option<CellKind>,
    col_span: bool,
}

pub(crate) enum Content {
    Text(SharedString),
    Element(AnyElement),
    Lines(AnyElement),
}

impl Td {
    pub fn new(text: impl Into<SharedString>) -> Self {
        Self {
            content: Content::Text(text.into()),
            kind: None,
            col_span: false,
        }
    }

    /// A cell holding an element. In an `Issues` table the element is a tag (IssueTable's
    /// cells hold no other), raised by `--tm-space-1` so its word lines up with the title's.
    pub fn element(element: impl IntoElement) -> Self {
        Self {
            content: Content::Element(element.into_any_element()),
            kind: None,
            col_span: false,
        }
    }

    /// A cell holding lines of text of its own, such as an issue's title over how many of its
    /// decisions are open: drawn where text is, not raised as a tag is.
    pub fn lines(element: impl IntoElement) -> Self {
        Self {
            content: Content::Lines(element.into_any_element()),
            kind: None,
            col_span: false,
        }
    }

    /// What the cell holds in an issue table: a key, a title or a quiet value.
    pub fn kind(mut self, kind: CellKind) -> Self {
        self.kind = Some(kind);
        self
    }

    /// Spans every column, as `colSpan` set to the column count.
    pub fn col_span(mut self, all: bool) -> Self {
        self.col_span = all;
        self
    }
}

/// What a row takes from its table: the column widths (`None` takes what is left), whether the
/// table is compact, interactive or an `Issues` table, and whether the row is the first.
#[derive(Clone, Default)]
pub(crate) struct Layout {
    pub columns: Vec<Option<Pixels>>,
    pub compact: bool,
    pub interactive: bool,
    pub issues: bool,
    pub first: bool,
}

impl Layout {
    /// A cell's box in column `i`, with the cell padding the sample measured: an
    /// `Issues` table's cells, or a compact or a default table's cells.
    pub(crate) fn cell(&self, i: usize, span: bool, cx: &App) -> Div {
        let rest = State::Rest;
        let look = if self.issues {
            look::get(cx, "IssueTable", "tm-issue-quiet tm-issues", rest)
        } else if self.compact {
            look::get(cx, "HTMLTable", "td: compact interactive", rest)
        } else {
            look::get(cx, "HTMLTable", "td: default", rest)
        };
        let cell = padded(type_of(div(), &look), &look);
        match self.columns.get(i) {
            Some(Some(width)) if !span => cell.flex_none().w(*width),
            _ => cell.flex_1().min_w_0(),
        }
    }

    /// A head's box: the measured head's type and its padding above and below, and the side
    /// padding of the table's cells; across every column when `span`.
    pub(crate) fn head(&self, i: usize, span: bool, cx: &App) -> Div {
        let rest = State::Rest;
        let head = if self.compact {
            look::get(cx, "HTMLTable", "th: compact interactive", rest)
        } else {
            look::get(cx, "HTMLTable", "th: default", rest)
        };
        type_of(self.cell(i, span, cx), &head)
            .pt(head.padding.top)
            .pb(head.padding.bottom)
    }

    /// The ground and lines of a row: selected, the first under the heads, or neither.
    fn row(&self, selected: bool, state: State, cx: &App) -> Look {
        match (self.issues, selected, self.first) {
            (true, true, true) => look::get(
                cx,
                "IssueTable",
                "first-row selected tm-issue-quiet tm-issues",
                state,
            ),
            (true, true, false) => {
                look::get(cx, "IssueTable", "selected tm-issue-quiet tm-issues", state)
            }
            (true, false, true) => look::get(
                cx,
                "IssueTable",
                "first-row tm-issue-quiet tm-issues",
                state,
            ),
            (true, false, false) => look::get(cx, "IssueTable", "tm-issue-quiet tm-issues", state),
            (false, true, _) => look::get(
                cx,
                "HTMLTable",
                "td: compact first-row interactive selected",
                state,
            ),
            (false, false, true) => look::get(cx, "HTMLTable", "td: first-row", state),
            (false, false, false) => look::get(cx, "HTMLTable", "td: compact interactive", state),
        }
    }
}

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct TableRow {
    id: ElementId,
    selected: bool,
    on_click: Option<OnClick>,
    cells: Vec<Td>,
    head: Option<Th>,
    pub(crate) layout: Layout,
}

impl TableRow {
    /// A row. `id` is the row's identity in the window, as React's `key`.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            selected: false,
            on_click: None,
            cells: Vec::new(),
            head: None,
            layout: Layout::default(),
        }
    }

    /// Draws the row as the selected one.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// The next cell.
    pub fn child(mut self, cell: Td) -> Self {
        self.cells.push(cell);
        self
    }

    /// A head across every column, `<th colSpan scope="colgroup">`, for a group row.
    pub fn head(mut self, head: Th) -> Self {
        self.head = Some(head);
        self
    }
}

impl RenderOnce for TableRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let layout = self.layout;
        // A raised tag's line box: the tag above its baseline, which is its icon's foot, less
        // the raise; then the text's reach below the baseline.
        let tag = look::get(cx, "IssueTable", "minimal tm-issues tm-status", State::Rest);
        let tag_line = tag.padding.top + size::icon(cx) - space::s1(cx) + below_baseline(window);
        // The tag is raised so its word sits on the baseline of the text in the cells beside
        // it; the line of the tag's word is its height less its
        // padding.
        let text = look::get(cx, "IssueTable", "tm-issue-title tm-issues", State::Rest);
        let word = tag.height - tag.padding.top - tag.padding.bottom;
        let raise = tag.padding.top + baseline(cx, tag.font_size, word)
            - baseline(cx, text.font_size, text.height);
        let cells = self.cells.into_iter().enumerate().map(|(i, td)| {
            let mut cell = layout.cell(i, td.col_span, cx);
            if let Some(kind) = td.kind {
                cell = in_kind(cell, kind, cx);
            }
            match td.content {
                Content::Text(text) => cell.child(text),
                Content::Element(element) if layout.issues => cell.child(
                    div()
                        .h(tag_line)
                        .child(div().flex().mt(-raise).child(element)),
                ),
                Content::Element(element) | Content::Lines(element) => cell.child(element),
            }
        });

        // The row's ground and its lines (inset shadows): the selected row's accent wash with a
        // line above and below, or Blueprint's line under the column heads on the first row.
        let rest = layout.row(self.selected, State::Rest, cx);
        let grouping = self.head.is_some();
        let head = self.head.map(|th| {
            let cell = layout.head(0, true, cx);
            match th.content {
                Content::Text(text) => cell.child(text),
                Content::Element(element) | Content::Lines(element) => cell.child(element),
            }
        });
        let selector = format!("{}", self.id);
        let mut row = div()
            .id(self.id)
            .debug_selector({
                let selector = selector.clone();
                || selector
            })
            .flex()
            .items_start()
            .w_full()
            .bg(rest.background)
            .children(head)
            .children(cells);
        if !rest.shadow.is_empty() {
            row = row.shadow(rest.shadow);
        }
        // A group row's head is a `th`, which Blueprint's interactive hover leaves alone.
        let interactive = layout.interactive && !grouping;
        if interactive {
            let hover = layout.row(self.selected, State::Hover, cx).background;
            row = row.cursor_pointer().hover(move |style| style.bg(hover));
        }
        if let Some(handler) = self.on_click {
            // A row that opens something takes the focus by Tab, and Enter or Space on it
            // clicks it.
            let focus = window.use_keyed_state(
                ElementId::Name(format!("{selector}-focus").into()),
                cx,
                |_, cx| cx.focus_handle().tab_stop(true),
            );
            let focus = focus.read(cx).clone();
            // A click puts the focus on the row, as a browser does, so Tab goes on from it.
            let on_press = focus.clone();
            row = row
                .track_focus(&focus)
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    on_press.focus(window, cx)
                })
                .on_click(move |event, window, cx| handler(event, window, cx));
        }
        row
    }
}

/// The Key cell's look.
fn key_look(cx: &App) -> Look {
    look::get(
        cx,
        "IssueTable",
        "tm-issue-key tm-issues tm-mono",
        State::Rest,
    )
}

/// The width a Key cell needs to show `key` whole: its characters in the code face, where each
/// takes the same width, and the cell's padding.
pub fn key_width(key: &str, cx: &App) -> Pixels {
    let look = key_look(cx);
    let system = cx.text_system();
    let id = system.resolve_font(&font(text::code_family(cx)));
    let advance = system
        .advance(id, look.font_size, '0')
        .map(|size| size.width)
        .unwrap_or(look.font_size * 0.6);
    (advance * key.chars().count() as f32).ceil() + look.padding.left + look.padding.right
}

/// How an issue table's cell of `kind` draws its text.
fn in_kind(cell: Div, kind: CellKind, cx: &App) -> Div {
    let rest = State::Rest;
    match kind {
        CellKind::Key => {
            let key = key_look(cx);
            padded(type_of(code(cell, cx), &key), &key)
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
        }
        CellKind::Title => in_role(cell, TextRole::Title, cx),
        CellKind::Quiet => {
            let quiet = look::get(cx, "IssueTable", "tm-issue-quiet tm-issues", rest);
            padded(type_of(cell, &quiet), &quiet)
        }
    }
}
