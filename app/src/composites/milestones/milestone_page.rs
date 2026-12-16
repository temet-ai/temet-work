//! MilestonePage: what the right-hand column shows for a milestone: a fixed head with its links
//! and close, and under it, scrolling, the run button and the title, its figures, the Run card
//! with its queue and times, and the Issues card with the open issues and the closed ones.

use std::collections::BTreeSet;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ElementId, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    SharedString, StatefulInteractiveElement, Styled, Window, div, px,
};
use temet_work_view::milestone_run::{Action, RunState};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::controls::fold_toggle::{FoldBody, FoldToggle};
use crate::components::controls::input_group::InputGroup;
use crate::components::controls::run_button::{RunButton, RunLook, RunSize};
use crate::components::feedback::progress_bar::ProgressBar;
use crate::components::labels::heading::{Heading, HeadingSize};
use crate::components::labels::icon::IconName;
use crate::components::labels::text::{Text, TextRole};
use crate::components::lists::issue_line::IssueLine;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::head_row::{HeadRow, HeadRowKind};
use crate::components::surfaces::pane_close::PaneClose;
use crate::components::surfaces::section::{Section, SectionCard};
use crate::composites::issues::issue_table::IssueSummary;
use crate::list_state::number_of;
use crate::theme::Intent;

/// One of the times a person can set: its action, what the field holds, why it was not taken and
/// the time already set for it.
#[derive(Clone, Debug, PartialEq)]
pub struct AtRow {
    pub action: Action,
    pub label: SharedString,
    pub typed: SharedString,
    pub why: Option<SharedString>,
    /// The time set for it in words, such as "Pauses at 18:00".
    pub set: Option<SharedString>,
}

/// What the page draws.
#[derive(Clone, Debug, PartialEq)]
pub struct MilestoneFacts {
    pub name: SharedString,
    /// The state as the run button shows it.
    pub state: RunState,
    pub tip: SharedString,
    /// "running · 5 open · 3 closed · due 12 Dec".
    pub meta: SharedString,
    pub progress: f32,
    /// The milestone on its tracker: the link's words and its address.
    pub tracker: Option<(SharedString, SharedString)>,
    /// What the Run card says of the state.
    pub run_words: SharedString,
    /// The queue in words, while the milestone runs.
    pub queue: Option<SharedString>,
    pub at_rows: Vec<AtRow>,
    pub issues: Vec<IssueSummary>,
    /// How many of its issues are closed, and those the repository closed this week.
    pub closed_count: usize,
    pub closed: Vec<IssueSummary>,
    /// The titles of the cards folded to their heads.
    pub folded: BTreeSet<SharedString>,
}

type OnPlain = Rc<dyn Fn(&mut Window, &mut App)>;
type OnAt = Rc<dyn Fn(Action, &SharedString, &mut Window, &mut App)>;
type OnAction = Rc<dyn Fn(Action, &mut Window, &mut App)>;
type OnUrl = Rc<dyn Fn(&SharedString, &mut App)>;
type OnOpen = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct MilestonePage {
    facts: MilestoneFacts,
    on_run: Option<OnPlain>,
    on_stop: Option<OnPlain>,
    on_new_issue: Option<OnPlain>,
    on_close: Option<OnPlain>,
    on_typed: Option<OnAt>,
    on_set: Option<OnAt>,
    on_clear: Option<OnAction>,
    on_cancel: Option<OnAction>,
    on_url: Option<OnUrl>,
    on_open: Option<OnOpen>,
    on_fold: Option<OnOpen>,
}

impl MilestonePage {
    pub fn new(facts: MilestoneFacts) -> Self {
        Self {
            facts,
            on_run: None,
            on_stop: None,
            on_new_issue: None,
            on_close: None,
            on_typed: None,
            on_set: None,
            on_clear: None,
            on_cancel: None,
            on_url: None,
            on_open: None,
            on_fold: None,
        }
    }

    /// Called by a click on the run button.
    pub fn on_run(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_run = Some(Rc::new(handler));
        self
    }

    pub fn on_stop(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    pub fn on_new_issue(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_new_issue = Some(Rc::new(handler));
        self
    }

    pub fn on_close(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(handler));
        self
    }

    /// Called with the text of a time's field each time the person changes it.
    pub fn on_typed(
        mut self,
        handler: impl Fn(Action, &SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_typed = Some(Rc::new(handler));
        self
    }

    /// Called with the text of a time's field when the person presses Enter in it.
    pub fn on_set(
        mut self,
        handler: impl Fn(Action, &SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_set = Some(Rc::new(handler));
        self
    }

    /// Called when the person presses Escape in a time's field.
    pub fn on_clear(mut self, handler: impl Fn(Action, &mut Window, &mut App) + 'static) -> Self {
        self.on_clear = Some(Rc::new(handler));
        self
    }

    /// Called by the Cancel of a time already set.
    pub fn on_cancel(mut self, handler: impl Fn(Action, &mut Window, &mut App) + 'static) -> Self {
        self.on_cancel = Some(Rc::new(handler));
        self
    }

    pub fn on_url(mut self, handler: impl Fn(&SharedString, &mut App) + 'static) -> Self {
        self.on_url = Some(Rc::new(handler));
        self
    }

    /// Called with the title of a card the person folds to its head or opens again.
    pub fn on_fold(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_fold = Some(Rc::new(handler));
        self
    }

    /// Called with the key of an issue the person opens.
    pub fn on_open(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_open = Some(Rc::new(handler));
        self
    }
}

fn look(state: RunState) -> RunLook {
    match state {
        RunState::WithGroup | RunState::Running => RunLook::Running,
        RunState::Paused => RunLook::Paused,
        RunState::Stopped => RunLook::Stopped,
    }
}

fn at_row(row: &AtRow, page: &MilestonePage) -> AnyElement {
    let id = format!("at-{}", row.action.name());
    let action = row.action;
    let mut field = InputGroup::new(ElementId::Name(id.clone().into()))
        .value(row.typed.clone())
        .placeholder("hh:mm")
        .intent(if row.why.is_some() {
            Intent::Danger
        } else {
            Intent::None
        });
    if let Some(handler) = page.on_typed.clone() {
        field = field.on_change(move |text, window, cx| handler(action, text, window, cx));
    }
    if let Some(handler) = page.on_set.clone() {
        field = field.on_enter(move |text, window, cx| handler(action, text, window, cx));
    }
    if let Some(handler) = page.on_clear.clone() {
        field = field.on_escape(move |window, cx| handler(action, window, cx));
    }
    let set = row.set.clone().map(|words| {
        let mut cancel = Button::new(ElementId::Name(format!("{id}-cancel").into()))
            .variant(Variant::Minimal)
            .size(Size::Small)
            .text("Cancel");
        if let Some(handler) = page.on_cancel.clone() {
            cancel = cancel.on_click(move |_, window, cx| handler(action, window, cx));
        }
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(Text::new(TextRole::Accent).child(words))
            .child(cancel)
    });
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_x(px(8.))
        .gap_y(px(4.))
        .min_h(px(32.))
        .child(
            Text::new(TextRole::Muted)
                .flex_none()
                .w(px(72.))
                .child(row.label.clone()),
        )
        .child(div().flex_none().w(px(150.)).child(field))
        .children(
            row.why
                .clone()
                .map(|why| Text::new(TextRole::Danger).child(why)),
        )
        .children(set)
        .into_any_element()
}

impl RenderOnce for MilestonePage {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let f = self.facts.clone();
        let name = f.name.clone();
        let link = |id: &str, icon: IconName, text: SharedString| {
            Button::new(ElementId::Name(id.to_string().into()))
                .variant(Variant::Minimal)
                .size(Size::Small)
                .icon(icon)
                .text(text)
        };
        let mut links = div()
            .flex()
            .flex_wrap()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(4.));
        if let Some((words, url)) = f.tracker.clone() {
            let mut tracker = link("milestone-tracker", IconName::Link, words);
            if let Some(handler) = self.on_url.clone() {
                tracker = tracker.on_click(move |_, _, cx| handler(&url, cx));
            }
            links = links.child(tracker);
        }
        let mut new_issue = link("milestone-new-issue", IconName::Add, "New issue".into());
        if let Some(handler) = self.on_new_issue.clone() {
            new_issue = new_issue.on_click(move |_, window, cx| handler(window, cx));
        }
        links = links.child(new_issue);
        if matches!(f.state, RunState::WithGroup | RunState::Running) {
            let mut stop = link("milestone-stop", IconName::Stop, "Stop".into());
            if let Some(handler) = self.on_stop.clone() {
                stop = stop.on_click(move |_, window, cx| handler(window, cx));
            }
            links = links.child(stop);
        }
        let close = self.on_close.clone().map(|handler| {
            PaneClose::new("milestone-close", move |window, cx| handler(window, cx))
        });
        let fold = |title: &'static str| {
            let handler = self.on_fold.clone()?;
            let folded = f.folded.contains(title);
            Some(FoldToggle::new(title, folded, move |window, cx| {
                handler(&title.into(), window, cx)
            }))
        };
        let links = div()
            .flex()
            .items_start()
            .justify_between()
            .child(links)
            .child(div().flex_none().children(close));

        let mut run =
            RunButton::new(name.clone(), look(f.state), RunSize::Page).tooltip(f.tip.clone());
        if let Some(handler) = self.on_run.clone() {
            run = run.on_click(move |window, cx| handler(window, cx));
        }
        let title = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(run)
            .child(Heading::new(name.to_string()).size(HeadingSize::Page));
        let meta = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(Text::new(TextRole::Muted).child(f.meta.clone()))
            .child(
                div()
                    .flex_none()
                    .w(px(160.))
                    .child(ProgressBar::new().intent(Intent::Primary).value(f.progress)),
            );

        let mut run_card = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(Text::new(TextRole::Label).child(f.run_words.clone()))
            .children(
                f.queue
                    .clone()
                    .map(|queue| Text::new(TextRole::Muted).child(queue)),
            );
        for row in &f.at_rows {
            run_card = run_card.child(at_row(row, &self));
        }
        let run_card = CutPanel::new()
            .padded(true)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(Heading::new("Run".to_string()).size(HeadingSize::Section))
                    .children(fold("Run")),
            )
            .child(FoldBody::new("Run", f.folded.contains("Run"), run_card));

        let open = self.on_open.clone();
        let line = |issue: &IssueSummary, done: bool| {
            let number = number_of(&issue.key).map_or_else(String::new, |n| n.to_string());
            let mut line = IssueLine::new(
                issue.key.clone(),
                number,
                issue.title.clone(),
                issue.stage,
                issue.status,
            )
            .squares(issue.squares.clone())
            .done(done);
            if let Some(handler) = open.clone() {
                let key = issue.key.clone();
                line = line.on_open(move |_, window, cx| handler(&key, window, cx));
            }
            line.into_any_element()
        };
        let mut rows: Vec<AnyElement> = f.issues.iter().map(|i| line(i, false)).collect();
        if f.closed_count > 0 {
            rows.push(
                Text::new(TextRole::Muted)
                    .px(px(8.))
                    .py(px(4.))
                    .child(format!("{} closed", f.closed_count))
                    .into_any_element(),
            );
            rows.extend(f.closed.iter().map(|i| line(i, true)));
        }
        let mut section = Section::new()
            .compact(true)
            .heading_level(2)
            .title("Issues");
        if let Some(fold) = fold("Issues") {
            section = section.right_element(fold);
        }
        let rows = FoldBody::new("Issues", f.folded.contains("Issues"), div().children(rows));
        section = section.child(SectionCard::new().padded(false).child(rows));
        let issues = CutPanel::new().child(section);

        div()
            .debug_selector(|| "milestone-page".to_string())
            .flex()
            .flex_col()
            .min_h_0()
            .child(HeadRow::new(HeadRowKind::Pane).flex_none().child(links))
            .child(
                div()
                    .id(ElementId::Name("milestone-page-scroll".into()))
                    .flex()
                    .flex_col()
                    .min_h_0()
                    .gap(px(14.))
                    .px(px(24.))
                    .py(px(20.))
                    .overflow_y_scroll()
                    .child(title)
                    .child(meta)
                    .child(run_card)
                    .child(issues),
            )
    }
}
