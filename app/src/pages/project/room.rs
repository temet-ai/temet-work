//! The room a person gives the window's parts: the widths and the height they dragged, the
//! sections they folded, and the pane they closed last, to open again. The sizes are kept on this
//! machine for the next window ([`crate::kept_room`]), and the daemon is told none of it.

use std::collections::BTreeSet;
use std::time::Instant;

use gpui::{
    AnyElement, AnyView, App, Context, FocusHandle, IntoElement, Pixels, SharedString, Size,
    WeakEntity, Window, px,
};

use super::Project;
use crate::components::controls::button::{Button, Size as ButtonSize, Variant};
use crate::components::motion;
use crate::components::surfaces::app_shell::{Leaving, nav_place, side_place};
use crate::composites::daemon::problem_list::RowsHeight;
use crate::kept_room::Sizes;
use crate::theme::size;

/// The pane a person closed: an issue's, a milestone's or a listed agent's.
#[derive(Clone, Debug, PartialEq)]
enum Closed {
    Issue(SharedString),
    Milestone(SharedString),
    Agent(String),
}

#[derive(Default)]
pub(super) struct Room {
    /// The window's size when it last drew.
    window: Size<Pixels>,
    /// The pane's width, and the width it has while it edits a stage.
    pane: Option<Pixels>,
    editor: Option<Pixels>,
    /// The height of the open list of problems' rows.
    problems: Option<Pixels>,
    /// The titles of the sections folded to their heads, in every pane.
    folded: BTreeSet<SharedString>,
    closed: Option<Closed>,
    /// The pane closed last while it goes back to its edge: its view, its width and since when.
    leaving: Option<(AnyView, Pixels, Instant)>,
    /// How many panes the person closed. A pane opened after one is new, with nothing to change
    /// from.
    closes: u64,
    stops: Option<Stops>,
}

/// Where the keyboard goes: the pane, and the page head's Reopen and Reset sizes.
#[derive(Clone, Debug, PartialEq)]
struct Stops {
    pane: FocusHandle,
    reopen: FocusHandle,
    reset: FocusHandle,
}

impl Room {
    fn stops(&mut self, cx: &mut App) -> Stops {
        let make = || Stops {
            pane: cx.focus_handle(),
            reopen: cx.focus_handle().tab_stop(true),
            reset: cx.focus_handle().tab_stop(true),
        };
        self.stops.get_or_insert_with(make).clone()
    }
}

/// What the page head offers: the pane closed last, as its button and its tooltip name it, and
/// whether a size is not the window's own.
#[derive(Clone, PartialEq)]
pub(super) struct RoomFacts {
    reopen: Option<(SharedString, SharedString)>,
    resized: bool,
    stops: Stops,
}

impl Project {
    /// Takes the window's size as it draws.
    pub(super) fn fit(&mut self, window: Size<Pixels>) {
        if self.room.window != window {
            self.room.window = window;
            self.dirty = true;
        }
    }

    /// The pane's width as the person dragged it; none for the window's own.
    pub(super) fn side_wanted(&self, editing: bool) -> Option<Pixels> {
        if editing {
            self.room.editor
        } else {
            self.room.pane
        }
    }

    /// The pane's width as it draws, and whether it covers the main column.
    pub(super) fn side_drawn(&self, cx: &App) -> (Pixels, bool) {
        let window = self.room.window.width;
        let left = nav_place(self.nav_width, self.nav_collapsed, window, cx);
        let editing = self.editing();
        side_place(self.side_wanted(editing), editing, window, left, cx)
    }

    /// Gives the pane this width, or the window's own for none.
    pub fn set_side_width(&mut self, width: Option<Pixels>) {
        if self.editing() {
            self.room.editor = width;
        } else {
            self.room.pane = width;
        }
        self.dirty = true;
    }

    /// Gives the open list of problems' rows this height, or the window's own for none.
    pub fn set_problems_height(&mut self, height: Option<Pixels>) {
        self.room.problems = height;
        self.dirty = true;
    }

    pub(super) fn problems_height(&self, cx: &App) -> RowsHeight {
        let range = size::problem_rows_range(cx, self.room.window.height);
        let wanted = self.room.problems;
        let most = wanted.unwrap_or_else(|| size::problem_rows_max(cx));
        RowsHeight {
            most: most.clamp(range.0, range.1),
            range,
        }
    }

    /// The sizes the person gave the window's parts.
    pub fn sizes(&self) -> Sizes {
        let pixels = |size: Option<Pixels>| size.map(f32::from);
        Sizes {
            nav: pixels(self.nav_width),
            nav_collapsed: self.nav_collapsed,
            pane: pixels(self.room.pane),
            editor: pixels(self.room.editor),
            problems: pixels(self.room.problems),
        }
    }

    /// Gives the window's parts the sizes a person gave them before.
    pub fn set_sizes(&mut self, sizes: Sizes) {
        self.nav_width = sizes.nav.map(px);
        self.nav_collapsed = sizes.nav_collapsed;
        self.room.pane = sizes.pane.map(px);
        self.room.editor = sizes.editor.map(px);
        self.room.problems = sizes.problems.map(px);
        self.dirty = true;
    }

    /// Gives the left column, the pane and the list of problems the window's own sizes again.
    pub fn reset_sizes(&mut self) {
        self.nav_width = None;
        self.room.pane = None;
        self.room.editor = None;
        self.room.problems = None;
        self.dirty = true;
    }

    /// The titles of the sections folded to their heads.
    pub fn folded(&self) -> &BTreeSet<SharedString> {
        &self.room.folded
    }

    /// Folds the section `title` to its head in every pane, or opens it again.
    pub fn toggle_section(&mut self, title: &SharedString) {
        if !self.room.folded.remove(title) {
            self.room.folded.insert(title.clone());
        }
        self.dirty = true;
    }

    /// The focus the pane holds, once the page has drawn. A form for a new issue has none, so a
    /// press beside its fields leaves the keyboard in them.
    pub(super) fn pane_focus(&self) -> Option<&FocusHandle> {
        let stops = self.room.stops.as_ref();
        stops
            .filter(|_| !self.creation.issue_open())
            .map(|stops| &stops.pane)
    }

    /// Closes the pane for a person, who can reopen it from the page head. A key pressed in the
    /// pane leaves the keyboard on that button.
    pub fn close_pane(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let closed = if let Some(key) = self.selected.clone() {
            Some(Closed::Issue(key))
        } else if let Some(name) = self.milestone_shown().cloned() {
            Some(Closed::Milestone(name))
        } else {
            let agent = self.agent_pane.as_ref();
            agent.map(|pane| Closed::Agent(pane.agent.id.0.clone()))
        };
        if closed.is_none() {
            return;
        }
        let drawn = self.room.window.width > Pixels::ZERO;
        let leaving = self.pane_view().filter(|_| drawn);
        let leaving = leaving.map(|view| (view, self.side_drawn(cx).0, motion::now(cx)));
        self.close();
        self.room.closed = closed;
        self.room.leaving = leaving;
        self.room.closes += 1;
        let stops = self.room.stops(cx);
        let outside = window.focused(cx).is_some_and(|focused| {
            focused.is_rendered(window) && !stops.pane.contains(&focused, window)
        });
        if window.last_input_was_keyboard() && !outside {
            stops.reopen.focus(window, cx);
        }
        self.changed(cx);
    }

    /// Forgets the pane closed last, as the page shows something else.
    pub(super) fn forget_closed(&mut self) {
        self.room.closed = None;
        self.room.leaving = None;
    }

    pub(super) fn closes(&self) -> u64 {
        self.room.closes
    }

    /// The view of the pane on show.
    fn pane_view(&self) -> Option<AnyView> {
        let parts = &self.parts;
        if !self.on_project() {
            return parts.agent_side.clone().map(AnyView::from);
        }
        match self.shown() {
            Some(_) => parts.pane.clone().map(AnyView::from),
            None => parts.milestone.clone().map(AnyView::from),
        }
    }

    /// The closed pane while it still goes, and none from then on.
    pub(super) fn pane_leaving(&mut self, cx: &App) -> Option<Leaving> {
        let (pane, width, since) = self.room.leaving.clone()?;
        if motion::now(cx).saturating_duration_since(since) >= motion::pane_leave_time(cx) {
            self.room.leaving = None;
            return None;
        }
        Some(Leaving {
            pane: pane.into_any_element(),
            width,
            since,
        })
    }

    /// The pane closed last, while none is open and the view still has what it showed.
    fn reopens(&self) -> Option<&Closed> {
        if self.selected.is_some()
            || self.milestone_shown().is_some()
            || self.agent_pane.is_some()
            || self.creation.issue_open()
        {
            return None;
        }
        self.room.closed.as_ref().filter(|closed| match closed {
            Closed::Issue(key) => self.on_project() && self.summary(key).is_some(),
            Closed::Milestone(name) => {
                self.on_project() && self.view.milestones.iter().any(|m| &m.name == name)
            }
            Closed::Agent(id) => self.view.all.agents.iter().any(|a| &a.id.0 == id),
        })
    }

    /// Opens the pane closed last again.
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.reopens().cloned() {
            Some(Closed::Issue(key)) => {
                self.select(&key);
            }
            Some(Closed::Milestone(name)) => self.open_milestone(&name),
            Some(Closed::Agent(id)) => self.open_listed_agent(&id, cx),
            None => return,
        }
        if let Some(focus) = self
            .pane_focus()
            .filter(|_| window.last_input_was_keyboard())
        {
            focus.focus(window, cx);
        }
        self.changed(cx);
    }

    pub(super) fn room_facts(&mut self, cx: &mut App) -> RoomFacts {
        let reopen = self.reopens().map(|closed| match closed {
            Closed::Issue(key) => {
                let number = key.rsplit('#').next().unwrap_or(key);
                (format!("Show #{number} again").into(), key.clone())
            }
            Closed::Milestone(name) => ("Show milestone again".into(), name.clone()),
            Closed::Agent(id) => ("Show agent again".into(), id.clone().into()),
        });
        let sizes = [
            self.nav_width,
            self.room.pane,
            self.room.editor,
            self.room.problems,
        ];
        RoomFacts {
            reopen,
            resized: sizes.iter().any(Option::is_some),
            stops: self.room.stops(cx),
        }
    }
}

/// Reopen and Reset sizes for a page head, each while there is something for it to do.
pub(super) fn room_actions(f: &RoomFacts, page: &WeakEntity<Project>) -> Vec<AnyElement> {
    let button = |id: &'static str, focus: &FocusHandle| {
        Button::new(id)
            .variant(Variant::Minimal)
            .size(ButtonSize::Small)
            .track_focus(focus)
    };
    let reopen = f.reopen.clone().map(|(text, name)| {
        let page = page.clone();
        button("pane-reopen", &f.stops.reopen)
            .text(text)
            .tooltip(name)
            .on_click(move |_, window, cx| {
                page.update(cx, |p, cx| p.reopen(window, cx)).ok();
            })
    });
    let reset = f.resized.then(|| {
        let page = page.clone();
        button("sizes-reset", &f.stops.reset)
            .text("Reset sizes")
            .on_click(move |_, _, cx| {
                page.update(cx, |p, cx| {
                    p.reset_sizes();
                    p.changed(cx);
                })
                .ok();
            })
    });
    let buttons = reopen.into_iter().chain(reset);
    buttons.map(IntoElement::into_any_element).collect()
}
