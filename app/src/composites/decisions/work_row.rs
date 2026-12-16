//! WorkRow: one issue that needs the person or can start, with why, and the one thing to do on it.
//! A press on the row opens the issue.

use std::rc::Rc;

use gpui::{
    App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::list_row::ListRow;
use crate::theme::space;

/// What a [`WorkRow`] draws.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkRowFacts {
    /// The issue, as `project#key`.
    pub key: SharedString,
    pub project: SharedString,
    pub title: SharedString,
    /// Why it is listed, such as "Stopped by you" and "5 issues wait for it".
    pub words: Vec<SharedString>,
    /// The button's text.
    pub action: SharedString,
    /// Why the button does nothing now.
    pub barred: Option<SharedString>,
    /// Whether what the button asked for is on its way.
    pub pending: bool,
}

/// Called with the row's issue.
pub type OnWork = Rc<dyn Fn(&WorkRowFacts, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct WorkRow {
    facts: WorkRowFacts,
    on_open: OnWork,
    on_act: OnWork,
}

impl WorkRow {
    pub fn new(facts: WorkRowFacts, on_open: OnWork, on_act: OnWork) -> Self {
        Self {
            facts,
            on_open,
            on_act,
        }
    }
}

impl RenderOnce for WorkRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = self.facts;
        let id = format!("work-{}", f.key);
        let focus = window.use_keyed_state(
            ElementId::Name(format!("{id}-focus").into()),
            cx,
            |_, cx| cx.focus_handle().tab_stop(true),
        );
        let focus = focus.read(cx).clone();
        let mut button = Button::new(SharedString::from(format!("{id}-act")))
            .size(Size::Small)
            .variant(Variant::Outlined)
            .text(f.action.clone())
            .disabled(f.barred.is_some())
            .loading(f.pending);
        if let Some(why) = f.barred.clone() {
            button = button.tooltip(why);
        }
        let (acted, act) = (f.clone(), self.on_act);
        let button = button.on_click(move |_, window, cx| {
            cx.stop_propagation();
            act(&acted, window, cx);
        });
        let button = div()
            .id(SharedString::from(format!("{id}-end")))
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(button);
        let mut meta = div()
            .flex()
            .flex_wrap()
            .gap_x(space::s3(cx))
            .child(Text::new(TextRole::Key).child(f.key.clone()));
        for words in &f.words {
            meta = meta.child("\u{b7}").child(words.clone());
        }
        let (opened, open) = (f.clone(), self.on_open);
        let selector = id.clone();
        div().debug_selector(move || selector).child(
            ListRow::new(f.title)
                .meta(meta)
                .inset(true)
                .end(button)
                .on_press(SharedString::from(id), &focus, move |window, cx| {
                    open(&opened, window, cx)
                }),
        )
    }
}
