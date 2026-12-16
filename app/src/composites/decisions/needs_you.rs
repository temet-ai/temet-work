//! NeedsYou: what waits on the person, in one attention panel: the issues nothing moves on until
//! they act, the one holding most others up first, then the agents' decisions that are costly to
//! undo, each with its Overturn. It draws nothing when there is none.

use std::rc::Rc;

use gpui::{App, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window, div};

use crate::components::controls::button::{Button, Size, Variant};
use crate::components::labels::heading::Heading;
use crate::components::labels::heading_title::HeadingTitle;
use crate::components::labels::icon::{Icon, IconName};
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::head_row::{HeadRow, HeadRowKind};
use crate::composites::decisions::decision_row::{DecisionRow, OverturnChoice, OverturnDraft};
use crate::composites::decisions::work_row::{OnWork, WorkRow, WorkRowFacts};
use crate::composites::issues::issue_pane::IssueDecision;

/// The rows drawn until the person asks for all of them.
pub const FIRST: usize = 5;

type OnOverturn = Rc<dyn Fn(&SharedString, &OverturnChoice, &mut Window, &mut App)>;
type OnDraft = Rc<dyn Fn(&SharedString, Option<OverturnDraft>, &mut App)>;
type OnToggle = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct NeedsYou {
    decisions: Vec<IssueDecision>,
    on_overturn: Option<OnOverturn>,
    on_draft: Option<OnDraft>,
    work: Vec<(WorkRowFacts, OnWork, OnWork)>,
    open: bool,
    on_open: Option<OnToggle>,
}

impl NeedsYou {
    /// The decisions, in the order given.
    pub fn new(decisions: Vec<IssueDecision>) -> Self {
        Self {
            decisions,
            on_overturn: None,
            on_draft: None,
            work: Vec::new(),
            open: false,
            on_open: None,
        }
    }

    /// The issues nothing moves on, over the decisions: a press opens one, and its button acts.
    pub fn work(mut self, rows: Vec<WorkRowFacts>, open: OnWork, act: OnWork) -> Self {
        let rows = rows.into_iter();
        self.work = rows.map(|r| (r, open.clone(), act.clone())).collect();
        self
    }

    /// Whether every row is drawn, and what asks for that or for the first rows again.
    pub fn open(mut self, open: bool, toggle: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.open = open;
        self.on_open = Some(Rc::new(toggle));
        self
    }

    /// Called with a decision's id, the option chosen and the reason.
    pub fn on_overturn(
        mut self,
        handler: impl Fn(&SharedString, &OverturnChoice, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_overturn = Some(Rc::new(handler));
        self
    }

    /// Called with a decision's id and what its overturn's confirm holds, as `draft` takes it.
    pub fn on_draft(
        mut self,
        handler: impl Fn(&SharedString, Option<OverturnDraft>, &mut App) + 'static,
    ) -> Self {
        self.on_draft = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for NeedsYou {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        let count = self.decisions.len() + self.work.len();
        if count == 0 {
            return div().hidden().into_any_element();
        }
        let title = HeadingTitle::new()
            .attention(true)
            .child(Icon::new(IconName::Notifications))
            .child("Needs you");
        let work = self
            .work
            .into_iter()
            .map(|(row, open, act)| WorkRow::new(row, open, act).into_any_element());
        let (on_overturn, on_draft) = (self.on_overturn, self.on_draft);
        let decisions = self.decisions.into_iter().map(|d| {
            let mut row = DecisionRow::new(d.id.clone(), d.decision)
                .inset(true)
                .default_draft(d.draft)
                .pending(d.pending)
                .error(d.error);
            if let Some(handler) = on_draft.clone() {
                let id = d.id.clone();
                row = row.on_draft(move |draft, cx| handler(&id, draft, cx));
            }
            match on_overturn.clone() {
                Some(handler) => {
                    let id = d.id;
                    row.on_overturn(move |choice, window, cx| handler(&id, choice, window, cx))
                }
                None => row,
            }
            .into_any_element()
        });
        let shown = if self.open || self.on_open.is_none() {
            count
        } else {
            FIRST
        };
        let rows: Vec<_> = work.chain(decisions).take(shown).collect();
        let more = self.on_open.filter(|_| count > FIRST).map(|toggle| {
            let words = if self.open {
                format!("Show the first {FIRST}")
            } else {
                format!("Show all {count}")
            };
            Button::new("needs-you-all")
                .variant(Variant::Minimal)
                .size(Size::Small)
                .text(words)
                .on_click(move |_, window, cx| toggle(window, cx))
        });
        CutPanel::new()
            .attention(true)
            .child(
                HeadRow::new(HeadRowKind::Panel)
                    .child(Heading::new(title).note(count.to_string()).icon_title(true)),
            )
            .children(rows)
            .children(more)
            .into_any_element()
    }
}
