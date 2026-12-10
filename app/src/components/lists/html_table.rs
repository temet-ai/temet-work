//! HTMLTable: a table with column heads over rows of cells, its rows TableRows. The columns take
//! the widths given in `colgroup`.

use gpui::{AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, Styled, Window, div};

use crate::components::lists::table_row::{Content, Layout, TableRow, Th};

#[derive(IntoElement, Default)]
pub struct HTMLTable {
    compact: bool,
    interactive: bool,
    issues: bool,
    colgroup: Vec<Option<Pixels>>,
    thead: Vec<Th>,
    tbody: Vec<Body>,
}

/// A body of rows: TableRows the table lays out, or rows drawn already in its layout.
enum Body {
    Rows(Vec<TableRow>),
    Drawn(Vec<AnyElement>),
}

impl HTMLTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Less padding above and below each cell.
    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Rows answer the pointer.
    pub fn interactive(mut self, interactive: bool) -> Self {
        self.interactive = interactive;
        self
    }

    /// An issue table: its rows and cells take IssueTable's looks, and a tag in a cell is
    /// raised so its word lines up with the text beside it.
    pub fn issues(mut self, issues: bool) -> Self {
        self.issues = issues;
        self
    }

    /// The column widths, `<colgroup>`: a width, or `None` for a column that takes what is left.
    pub fn colgroup(mut self, columns: impl IntoIterator<Item = Option<Pixels>>) -> Self {
        self.colgroup = columns.into_iter().collect();
        self
    }

    /// The column heads, `<thead>`.
    pub fn thead(mut self, heads: impl IntoIterator<Item = Th>) -> Self {
        self.thead = heads.into_iter().collect();
        self
    }

    /// A body of rows, `<tbody>`; each call adds one. The first row of each body has
    /// Blueprint's line under the heads.
    pub fn tbody(mut self, rows: impl IntoIterator<Item = TableRow>) -> Self {
        self.tbody.push(Body::Rows(rows.into_iter().collect()));
        self
    }

    /// A body of rows drawn already, each in the layout [`HTMLTable::layout`] gives it.
    pub fn tbody_drawn(mut self, rows: Vec<AnyElement>) -> Self {
        self.tbody.push(Body::Drawn(rows));
        self
    }

    /// What a row of the table takes from it, the first of its body when `first`.
    pub(crate) fn layout(&self, first: bool) -> Layout {
        Layout {
            columns: self.colgroup.clone(),
            compact: self.compact,
            interactive: self.interactive,
            issues: self.issues,
            first,
        }
    }
}

impl RenderOnce for HTMLTable {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let layout = self.layout(false);
        let heads = self.thead.into_iter().enumerate().map(|(i, th)| {
            let cell = layout.head(i, false, cx);
            match th.content {
                Content::Text(text) => cell.child(text),
                Content::Element(element) | Content::Lines(element) => cell.child(element),
            }
        });
        let rows = self.tbody.into_iter().flat_map(|body| -> Vec<AnyElement> {
            match body {
                Body::Rows(rows) => rows
                    .into_iter()
                    .enumerate()
                    .map(|(i, mut row)| {
                        row.layout = Layout {
                            first: i == 0,
                            ..layout.clone()
                        };
                        row.into_any_element()
                    })
                    .collect(),
                Body::Drawn(rows) => rows,
            }
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().flex().items_start().w_full().children(heads))
            .children(rows)
    }
}
