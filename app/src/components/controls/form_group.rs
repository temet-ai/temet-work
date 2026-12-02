//! FormGroup: a field with its label above it, such as RefineDialog's Title. `help` is a muted
//! line saying what the field gives, and `error` why what was typed does not read, in the danger
//! colour. `inline` puts the label and its help in a column beside the field, as the Add project
//! questions are laid out, so a long form stays short.

use gpui::{
    AnyElement, App, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    div,
};

use crate::components::labels::text::{Text, TextRole};
use crate::theme::look::{self, State};
use crate::theme::{size, space};

#[derive(IntoElement)]
pub struct FormGroup {
    label: Option<SharedString>,
    help: Option<SharedString>,
    error: Option<SharedString>,
    inline: bool,
    children: Vec<AnyElement>,
}

impl FormGroup {
    pub fn new() -> Self {
        Self {
            label: None,
            help: None,
            error: None,
            inline: false,
            children: Vec::new(),
        }
    }

    /// The field's label, over it.
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }

    /// What the field gives, muted and small: under the field, or under the label when inline.
    pub fn help(mut self, help: impl Into<SharedString>) -> Self {
        self.help = Some(help.into());
        self
    }

    /// Why what was typed does not read, under the field in the danger colour.
    pub fn error(mut self, error: Option<SharedString>) -> Self {
        self.error = error;
        self
    }

    /// The label and its help in a column at the left, three fifths of the row, and the field in
    /// one at the right; a label of one line sits level with a field's text.
    pub fn inline(mut self, inline: bool) -> Self {
        self.inline = inline;
        self
    }
}

impl Default for FormGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for FormGroup {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for FormGroup {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let gap = size::label_gap(cx);
        let help = self
            .help
            .map(|help| Text::new(TextRole::Note).mt(gap).child(help));
        let error = self
            .error
            .map(|why| Text::new(TextRole::Danger).mt(gap).child(why));
        if self.inline {
            // `.bp6-form-group.bp6-inline label.bp6-label { line-height: 30px }`, a field's
            // height: a label of one line sits level with the field's text, and a longer one
            // starts at the field's top.
            let field = look::get(cx, "InputGroup", "default", State::Rest);
            let label = self.label.map(|label| {
                div()
                    .flex()
                    .items_center()
                    .min_h(field.height)
                    .child(div().flex_1().min_w_0().child(label))
            });
            // The label's column takes 3 shares of the row and the field's 2, as RefineDialog's
            // columns: a question is longer than its answer.
            let column = |share: f32| div().flex_grow(share).flex_basis(Pixels::ZERO).min_w_0();
            // Rows of a form laid out inline sit closer than stacked groups, so Add project's
            // nine questions fit a 900 px window.
            return div()
                .flex()
                .items_start()
                .gap(space::s4(cx))
                .mb(space::s5(cx))
                .child(column(3.).children(label).children(help))
                .child(column(2.).children(self.children).children(error))
                .into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .mb(size::form_gap(cx))
            .children(self.label.map(|label| div().mb(gap).child(label)))
            .children(self.children)
            .children(help)
            .children(error)
            .into_any_element()
    }
}
