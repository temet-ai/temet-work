//! NextWork: the issue each project can start next, in one panel, each with its Start. It draws
//! nothing when there is none.

use gpui::{App, IntoElement, ParentElement, RenderOnce, Styled, Window, div};

use crate::components::labels::heading::Heading;
use crate::components::surfaces::cut_panel::CutPanel;
use crate::components::surfaces::head_row::{HeadRow, HeadRowKind};
use crate::composites::decisions::work_row::{OnWork, WorkRow, WorkRowFacts};

#[derive(IntoElement)]
pub struct NextWork {
    rows: Vec<WorkRowFacts>,
    on_open: OnWork,
    on_start: OnWork,
}

impl NextWork {
    pub fn new(rows: Vec<WorkRowFacts>, on_open: OnWork, on_start: OnWork) -> Self {
        Self {
            rows,
            on_open,
            on_start,
        }
    }
}

impl RenderOnce for NextWork {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        if self.rows.is_empty() {
            return div().hidden().into_any_element();
        }
        let (open, start) = (self.on_open, self.on_start);
        let mut heading = Heading::new("Next");
        if let Some(why) = self.rows.iter().find_map(|row| row.barred.clone()) {
            heading = heading.note(why);
        }
        CutPanel::new()
            .child(HeadRow::new(HeadRowKind::Panel).child(heading))
            .children(
                self.rows
                    .into_iter()
                    .map(|row| WorkRow::new(row, open.clone(), start.clone())),
            )
            .into_any_element()
    }
}
