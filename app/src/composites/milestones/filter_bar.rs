//! FilterBar: above the milestone cards, a search field, the status panel's button and a button
//! that folds or opens every card.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    App, InteractiveElement, IntoElement, KeyDownEvent, ParentElement, RenderOnce, SharedString,
    Styled, Window, div, px,
};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::check_row::{CheckRow, Tint};
use crate::components::controls::input_group::InputGroup;
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::components::overlays::menu::menu_box;
use crate::components::overlays::popover::Popover;
use crate::list_state::IssueStatus;
use crate::theme::Hue;

/// What the bar draws.
#[derive(Clone, Debug, PartialEq)]
pub struct FilterFacts {
    pub query: SharedString,
    /// How many issues the filter leaves, of `total`.
    pub shown: usize,
    pub total: usize,
    pub hidden: BTreeSet<IssueStatus>,
    /// How many issues each status holds.
    pub counts: Vec<(IssueStatus, usize)>,
    pub panel_open: bool,
    /// Whether every card is folded, so the button opens them.
    pub all_folded: bool,
}

/// The colour of a status's checkbox.
pub fn tint(status: IssueStatus) -> Tint {
    match status {
        IssueStatus::NeedsYou => Tint::Attention,
        IssueStatus::Busy => Tint::Hue(Hue::Working),
        IssueStatus::Between => Tint::Hue(Hue::Review),
        IssueStatus::Waits => Tint::Hue(Hue::Arbiter),
        IssueStatus::NotStarted => Tint::Muted,
        IssueStatus::Done => Tint::Hue(Hue::Done),
    }
}

/// The tooltip of the status button: "Filtered by status" and the hidden ones, when any is.
pub fn filter_tip(hidden: &BTreeSet<IssueStatus>) -> String {
    if hidden.is_empty() {
        return "Filter by status".into();
    }
    let names: Vec<&str> = hidden.iter().map(|s| s.label()).collect();
    format!("Filtered by status, hidden: {}", names.join(", "))
}

type OnQuery = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;
type OnStatus = Rc<dyn Fn(IssueStatus, &mut Window, &mut App)>;
type OnPlain = Rc<dyn Fn(&mut Window, &mut App)>;
type OnOpen = Rc<dyn Fn(bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct FilterBar {
    facts: FilterFacts,
    on_query: Option<OnQuery>,
    on_enter: Option<OnPlain>,
    on_toggle: Option<OnStatus>,
    on_only: Option<OnStatus>,
    on_show_all: Option<OnPlain>,
    on_fold_all: Option<OnPlain>,
    on_panel: Option<OnOpen>,
}

impl FilterBar {
    pub fn new(facts: FilterFacts) -> Self {
        Self {
            facts,
            on_query: None,
            on_enter: None,
            on_toggle: None,
            on_only: None,
            on_show_all: None,
            on_fold_all: None,
            on_panel: None,
        }
    }

    /// Called with the text each time the person changes it, or clears it.
    pub fn on_query(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_query = Some(Rc::new(handler));
        self
    }

    /// Called when a status's checkbox is pressed.
    pub fn on_toggle(
        mut self,
        handler: impl Fn(IssueStatus, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_toggle = Some(Rc::new(handler));
        self
    }

    /// Called when a status's "only" is pressed; on the last one shown it shows all.
    pub fn on_only(
        mut self,
        handler: impl Fn(IssueStatus, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_only = Some(Rc::new(handler));
        self
    }

    pub fn on_show_all(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_show_all = Some(Rc::new(handler));
        self
    }

    pub fn on_fold_all(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_fold_all = Some(Rc::new(handler));
        self
    }

    /// Called when Enter is pressed in the search.
    pub fn on_enter(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_enter = Some(Rc::new(handler));
        self
    }

    /// Called with whether the person asks the status panel open or shut.
    pub fn on_panel(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_panel = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for FilterBar {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = self.facts;
        let searching = !f.query.trim().is_empty();
        let mut search = InputGroup::new("list-search")
            .left_icon(IconName::Search)
            .placeholder("Search issues")
            .value(f.query.clone())
            .fill(true);
        if let Some(handler) = self.on_enter.clone() {
            search = search.on_enter(move |_, window, cx| handler(window, cx));
        }
        if let Some(handler) = self.on_query.clone() {
            search = search.on_change(move |text, window, cx| handler(text, window, cx));
        }
        let mut field = div().flex().flex_1().min_w_0().items_center().gap(px(8.));
        field = field.child(div().flex_1().min_w_0().child(search));
        if searching {
            field = field
                .child(Text::new(TextRole::Quiet).child(format!("{} of {}", f.shown, f.total)));
            let mut clear = Button::new("list-search-clear")
                .icon(IconName::Cross)
                .variant(Variant::Minimal)
                .size(Size::Small)
                .tooltip("Clear the search");
            if let Some(handler) = self.on_query.clone() {
                clear = clear
                    .on_click(move |_, window, cx| handler(&SharedString::default(), window, cx));
            }
            field = field.child(clear);
        }
        if let Some(handler) = self.on_query.clone() {
            field = field.on_key_down(move |event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    handler(&SharedString::default(), window, cx);
                }
            });
        }

        let any_hidden = !f.hidden.is_empty();
        let shown_left = IssueStatus::ALL
            .iter()
            .filter(|s| !f.hidden.contains(s))
            .count();
        let mut panel = menu_box(cx).w(px(250.));
        if any_hidden {
            let mut show = Button::new("status-show-all")
                .text("Show all")
                .variant(Variant::Minimal)
                .size(Size::Small);
            if let Some(handler) = self.on_show_all.clone() {
                show = show.on_click(move |_, window, cx| handler(window, cx));
            }
            panel = panel.child(div().flex().justify_end().child(show));
        }
        let group = |title: &str| {
            Text::new(TextRole::Muted)
                .px(px(8.))
                .py(px(4.))
                .child(title.to_string())
        };
        let count_of = |s: IssueStatus| {
            f.counts
                .iter()
                .find(|(k, _)| *k == s)
                .map_or(0, |(_, n)| *n)
        };
        let row = |status: IssueStatus| {
            let hidden = f.hidden.contains(&status);
            let last = !hidden && shown_left == 1;
            let mut row = CheckRow::new(status.name(), status.label(), count_of(status))
                .checked(!hidden)
                .tint(tint(status))
                .only_word(if last { "all" } else { "only" });
            if let Some(handler) = self.on_toggle.clone() {
                row = row.on_toggle(move |_, window, cx| handler(status, window, cx));
            }
            if let Some(handler) = self.on_only.clone() {
                row = row.on_only(move |_, window, cx| handler(status, window, cx));
            }
            row
        };
        panel = panel.child(group("Status"));
        for status in IssueStatus::ALL
            .into_iter()
            .filter(|s| *s != IssueStatus::Done)
        {
            panel = panel.child(row(status));
        }
        panel = panel
            .child(group("Closed this week"))
            .child(row(IssueStatus::Done));

        let button = Button::new("status-filter")
            .icon(if any_hidden {
                IconName::FilterKeep
            } else {
                IconName::Filter
            })
            .variant(Variant::Minimal)
            .tooltip(filter_tip(&f.hidden));
        let mut popover = Popover::new("status-filter-popover")
            .child(button)
            .content(panel)
            .is_open(f.panel_open);
        if let Some(handler) = self.on_panel.clone() {
            popover = popover.on_interaction(move |open, window, cx| handler(open, window, cx));
        }
        let mut fold = Button::new("fold-all")
            .icon(if f.all_folded {
                IconName::Plus
            } else {
                IconName::Minus
            })
            .variant(Variant::Minimal)
            .disabled(searching)
            .tooltip(if f.all_folded {
                "Open every milestone"
            } else {
                "Fold every milestone"
            });
        if let Some(handler) = self.on_fold_all {
            fold = fold.on_click(move |_, window, cx| handler(window, cx));
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .h(px(32.))
            .w_full()
            .child(field)
            .child(popover)
            .child(fold)
    }
}
