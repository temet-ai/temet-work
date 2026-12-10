//! Part: a piece of a page that is an entity of its own. It holds the facts it draws and builds
//! its composite from them; [`Part::sync`] notifies it only when they change, so the window draws
//! it again then and takes it from its cache otherwise.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, AnyView, App, Context, Entity, IntoElement, ParentElement, Pixels, Render,
    StyleRefinement, Styled, Window, canvas, div,
};

/// Builds a part's composite from its facts.
pub type Build<F> = Rc<dyn Fn(&F, &mut Window, &mut App) -> AnyElement>;

/// How a part goes into its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Drawn from its cache, at the height it last drew at and the width its page gives it,
    /// until its facts or that width change.
    Cached,
    /// Drawn whenever its page is: a part that holds other parts, or whose height its page
    /// sets from what it holds.
    Every,
}

/// How often a part has been drawn, and how often its facts changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub renders: usize,
    pub changes: usize,
}

/// A part of a page: its facts, the composite it builds from them, and how it goes into the page.
pub struct Part<F> {
    facts: F,
    build: Build<F>,
    slot: Slot,
    counts: Counts,
    /// The height it drew at last, which its cached slot takes.
    height: Rc<Cell<Option<Pixels>>>,
    /// Its facts changed while the window was drawing: the slot of that frame draws it anew.
    fresh: bool,
}

impl<F: Clone + PartialEq + 'static> Part<F> {
    pub fn new(facts: F, slot: Slot, build: Build<F>) -> Self {
        Self {
            facts,
            build,
            slot,
            counts: Counts::default(),
            height: Rc::new(Cell::new(None)),
            fresh: false,
        }
    }

    /// The facts it draws.
    pub fn facts(&self) -> &F {
        &self.facts
    }

    /// How often it has been drawn and its facts changed.
    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Takes `facts`, and notifies the part when they differ from the ones it holds, so the next
    /// frame draws it again. Returns whether they differed.
    pub fn sync(&mut self, facts: F, cx: &mut Context<Self>) -> bool {
        if !self.take(facts) {
            return false;
        }
        cx.notify();
        true
    }

    /// [`Part::sync`] for facts its page found while the window draws, when a notification no
    /// longer reaches the frame: the slot made next draws the part anew.
    pub fn sync_drawing(&mut self, facts: F) -> bool {
        let changed = self.take(facts);
        self.fresh |= changed;
        changed
    }

    /// [`Part::sync_drawing`] for a change to some of its facts.
    pub fn sync_drawing_with(&mut self, change: impl FnOnce(&mut F)) -> bool {
        let mut facts = self.facts.clone();
        change(&mut facts);
        self.sync_drawing(facts)
    }

    /// [`Part::sync`] for a change to some of its facts.
    pub fn sync_with(&mut self, change: impl FnOnce(&mut F), cx: &mut Context<Self>) -> bool {
        let mut facts = self.facts.clone();
        change(&mut facts);
        self.sync(facts, cx)
    }

    fn take(&mut self, facts: F) -> bool {
        if self.facts == facts {
            return false;
        }
        self.facts = facts;
        self.counts.changes += 1;
        true
    }

    /// The element that puts `part` into its page: from its cache, once it has drawn and while
    /// its facts are those it drew, else drawn in this frame.
    pub fn view(part: &Entity<Self>, cx: &App) -> AnyElement {
        let this = part.read(cx);
        let view = AnyView::from(part.clone());
        match this.height.get() {
            Some(height) if this.slot == Slot::Cached && !this.fresh => view
                .cached(StyleRefinement::default().w_full().h(height).flex_none())
                .into_any_element(),
            _ => view.into_any_element(),
        }
    }
}

impl<F: Clone + PartialEq + 'static> Render for Part<F> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.counts.renders += 1;
        let in_cache = self.height.get().is_some() && !self.fresh;
        self.fresh = false;
        let content = (self.build)(&self.facts, window, cx);
        if self.slot == Slot::Every {
            return content;
        }
        let height = self.height.clone();
        let part = cx.entity_id();
        div()
            .relative()
            .w_full()
            .flex()
            .flex_col()
            .child(content)
            .child(
                canvas(
                    move |bounds, window, cx| {
                        let was = height.replace(Some(bounds.size.height));
                        if in_cache && was.is_some_and(|h| h != bounds.size.height) {
                            window.defer(cx, move |_, cx| cx.notify(part));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .into_any_element()
    }
}
