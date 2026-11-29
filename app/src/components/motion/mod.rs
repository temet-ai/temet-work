//! Motion: how the window's parts move, as the design system's motion plan describes each
//! movement (`docs/plans/motion.md` in temet-design, `MOVEMENTS` in `ui/src/motion/movements.ts`).
//! `temet-work-style` does not carry the movements yet, so each one here is written from the plan
//! with the theme's durations and curves (`--tm-d-*`, `--tm-ease-*`).
//!
//! - [`Places`] and [`Travel`]: items that change place in a layout move from where they were
//!   drawn to where they are now; the item the person moved goes over the others, and an item new
//!   to the layout arrives once the others have made room (travel).
//! - [`Clip`]: an item closes upward to its top edge before it leaves (leave), or draws in from
//!   its left edge (join), without changing the layout around it.
//! - [`Tick`]: a number or a short phrase changes in place: the old value rises out of its box
//!   and the new one rises in.
//! - [`Tween`]: a size that eases from the value it is drawn at to a new one, such as a board
//!   column's width.
//!
//! A movement goes on from where things are drawn when another starts during it, and nothing
//! waits on one: what a click changes is in force at once. Under reduced motion nothing moves:
//! what appears or leaves fades over `--tm-d-state`, and a change of size or place is at once.
//! Times come from the app's clock, which tests advance by hand.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Point, RenderOnce, SharedString, Size, Styled,
    Window, div, point,
};

use crate::theme::motion as token;

/// The time now on the app's clock.
pub fn now(cx: &App) -> Instant {
    cx.background_executor().now()
}

/// Whether the person asked for reduced motion.
pub fn reduced(cx: &App) -> bool {
    cx.reduce_motion()
}

/// A movement's curve, as the plan names it for each step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Curve {
    /// `--tm-ease-out`: arriving, settling.
    Out,
    /// `--tm-ease-in`: leaving.
    In,
    /// `--tm-ease-state`: a change of state, such as a fade under reduced motion.
    State,
}

fn eased(curve: Curve, t: f32, cx: &App) -> f32 {
    match curve {
        Curve::Out => token::ease_out(cx)(t),
        Curve::In => token::ease_in(cx)(t),
        Curve::State => token::ease_state(cx)(t),
    }
}

/// A duration the plan names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Length {
    /// `--tm-d-state`.
    State,
    /// `--tm-d-small`.
    Small,
    /// `--tm-d-panel`.
    Panel,
}

pub fn length(length: Length, cx: &App) -> Duration {
    match length {
        Length::State => token::state(cx),
        Length::Small => token::small(cx),
        Length::Panel => token::panel(cx),
    }
}

/// `n` staggers, `--tm-d-stagger` each: the gap between items that arrive one after another.
pub fn stagger(n: usize, cx: &App) -> Duration {
    token::stagger(cx) * u32::try_from(n).unwrap_or(u32::MAX)
}

/// How far a step that started at `start` has got, from 0 to 1 on its curve, after `delay`, over
/// `length`. While it runs the window draws the next frame.
pub fn progress(
    start: Instant,
    delay: Duration,
    length: Length,
    curve: Curve,
    window: &Window,
    cx: &App,
) -> f32 {
    let total = self::length(length, cx);
    let gone = now(cx).saturating_duration_since(start);
    if gone < delay {
        window.request_animation_frame();
        return 0.;
    }
    let t = (gone - delay).as_secs_f32() / total.as_secs_f32().max(f32::EPSILON);
    if t >= 1. {
        return 1.;
    }
    window.request_animation_frame();
    eased(curve, t, cx)
}

/// Whether a step that started at `start` is over.
pub fn over(start: Instant, delay: Duration, length: Length, cx: &App) -> bool {
    now(cx).saturating_duration_since(start) >= delay + self::length(length, cx)
}

/// Where each keyed item of one layout was laid out and drawn in the last frame, relative to the
/// layout's own origin, so an item whose place changes travels from where it was drawn. A layout
/// holds one across frames, such as in its keyed state, and wraps its content in
/// [`Places::area`] and each item in [`Travel`].
#[derive(Clone, Default)]
pub struct Places(Rc<RefCell<Inner>>);

#[derive(Default)]
struct Inner {
    /// The layout's origin in this frame.
    origin: Point<Pixels>,
    /// The frames the layout has been drawn in.
    frame: u64,
    /// What the layout holds, as its owner sums it up: what its items are and where they go.
    layout: Option<u64>,
    /// Whether the layout changed in this frame: only then does an item that changed place
    /// travel, and an item new to the layout arrive. Between such frames items follow the layout
    /// as it is drawn, such as columns that ease to a new width or a window that is resized.
    changed: bool,
    items: HashMap<SharedString, Place>,
}

struct Place {
    /// Where it was laid out, relative to the layout's origin.
    laid: Point<Pixels>,
    /// Where it was drawn: laid out, plus its travel.
    drawn: Point<Pixels>,
    /// The frame it was last drawn in.
    frame: u64,
    /// Whether it has been laid out once: a place before that is no place to travel from.
    placed: bool,
    /// The travel under way: the offset it started from, when, and whether the person moved it.
    moving: Option<(Point<Pixels>, Instant, bool)>,
    /// When it came into the layout, after the layout's first frame.
    arrived: Option<Instant>,
}

impl Places {
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes what the layout holds in this frame, such as a hash of its items and the cells
    /// they are in. Called before its items are made, each frame.
    pub fn layout(&self, layout: u64) {
        let mut inner = self.0.borrow_mut();
        inner.changed = inner.layout.is_some_and(|l| l != layout);
        inner.layout = Some(layout);
    }

    /// Notes that the layout changed in this frame by an item's own doing, such as a card whose
    /// foot closed up: what moved travels.
    pub fn changed(&self) {
        self.0.borrow_mut().changed = true;
    }

    /// The layout's content, measured against its own origin, so scrolling the layout moves no
    /// item within it.
    pub fn area(&self, child: impl IntoElement) -> Area {
        Area {
            places: self.clone(),
            child: Some(child.into_any_element()),
        }
    }

    /// Whether `key` is still arriving or travelling: for a layout that keeps it in view.
    pub fn moving(&self, key: &str, cx: &App) -> bool {
        self.0
            .borrow()
            .items
            .get(key)
            .is_some_and(|p| p.moving.is_some() || p.arrived.is_some_and(|at| !arrived(at, cx)))
    }

    /// Forgets every item: the next frame draws them where they are, as on a first frame.
    pub fn reset(&self) {
        let mut inner = self.0.borrow_mut();
        inner.items.clear();
        inner.frame = 0;
    }
}

/// Whether an item that came into a layout at `at` has finished arriving: the others make room
/// for `--tm-d-small`, then it opens downward for `--tm-d-small`.
fn arrived(at: Instant, cx: &App) -> bool {
    over(at, length(Length::Small, cx), Length::Small, cx)
}

/// The content of a layout whose items travel: see [`Places::area`].
pub struct Area {
    places: Places,
    child: Option<AnyElement>,
}

impl Element for Area {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.child.as_mut().expect("laid out once");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        {
            let mut inner = self.places.0.borrow_mut();
            inner.frame += 1;
            let frame = inner.frame;
            // An item not drawn in the last frame has left the layout.
            inner.items.retain(|_, p| p.frame + 1 >= frame);
            inner.origin = bounds.origin;
        }
        if let Some(child) = self.child.as_mut() {
            child.prepaint(window, cx);
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// One item of a layout that travels when its place changes (travel). An item the person moved
/// (`lead`) goes over the others, on `--tm-d-panel`; the others on `--tm-d-small`. An item new to
/// the layout opens downward from its top edge once the others have made room. Under reduced
/// motion it takes its new place at once and fades in.
pub struct Travel {
    key: SharedString,
    places: Places,
    lead: bool,
    /// Where a lead item starts from, in window coordinates, such as where it was let go.
    from: Option<Point<Pixels>>,
    child: Option<AnyElement>,
    /// Whether the child is drawn after everything else, over the others.
    deferred: bool,
}

impl Travel {
    /// `child`, the item `key` of the layout `places` keeps.
    pub fn new(
        key: impl Into<SharedString>,
        places: &Places,
        child: impl IntoElement,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let key = key.into();
        // An item new to a layout drawn before arrives; under reduced motion it fades in.
        let fade = {
            let mut inner = places.0.borrow_mut();
            let place = inner.items.get(&key);
            if place.is_none() && inner.changed {
                // Noted now, so this frame already holds it closed.
                let frame = inner.frame;
                inner.items.insert(
                    key.clone(),
                    Place {
                        laid: Point::default(),
                        drawn: Point::default(),
                        frame,
                        placed: false,
                        moving: None,
                        arrived: Some(now(cx)),
                    },
                );
            }
            inner
                .items
                .get(&key)
                .and_then(|p| p.arrived)
                .filter(|_| reduced(cx))
                .map(|at| progress(at, Duration::ZERO, Length::State, Curve::State, window, cx))
        };
        let child = match fade {
            Some(shown) if shown < 1. => div().opacity(shown).child(child).into_any_element(),
            _ => child.into_any_element(),
        };
        Self {
            key,
            places: places.clone(),
            lead: false,
            from: None,
            child: Some(child),
            deferred: false,
        }
    }

    /// The item the person moved: it goes over the others, from `from` when given, such as
    /// where it was let go.
    pub fn lead(mut self, lead: bool, from: Option<Point<Pixels>>) -> Self {
        self.lead = lead;
        self.from = from;
        self
    }
}

impl Element for Travel {
    type RequestLayoutState = ();
    type PrepaintState = Option<ContentMask<Pixels>>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.child.as_mut().expect("laid out once");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<ContentMask<Pixels>> {
        let still = reduced(cx);
        let (offset, mask) = {
            let mut inner = self.places.0.borrow_mut();
            let rel = bounds.origin - inner.origin;
            let frame = inner.frame;
            let origin = inner.origin;
            let changed = inner.changed;
            let place = inner.items.entry(self.key.clone()).or_insert(Place {
                laid: rel,
                drawn: rel,
                frame,
                placed: true,
                moving: None,
                arrived: None,
            });
            if !place.placed {
                // Its first place: nothing to travel from.
                place.placed = true;
                place.laid = rel;
                place.drawn = rel;
            }
            if let (true, Some(from)) = (self.lead, self.from.take()) {
                // The item the person moved starts from where it was let go.
                place.moving = Some((from - origin - rel, now(cx), true));
            } else if place.laid != rel && changed {
                // From where it was drawn, which takes in a travel under way.
                place.moving = Some((place.drawn - rel, now(cx), self.lead));
            }
            place.laid = rel;
            place.frame = frame;
            let mut offset = Point::default();
            if let Some((from, start, lead)) = place.moving {
                let length = if lead { Length::Panel } else { Length::Small };
                let p = if still {
                    1.
                } else {
                    progress(start, Duration::ZERO, length, Curve::Out, window, cx)
                };
                if p >= 1. {
                    place.moving = None;
                } else {
                    offset = point(from.x * (1. - p), from.y * (1. - p));
                }
            }
            place.drawn = rel + offset;
            // An arriving item opens downward from its top edge once the others have made room.
            let mask = place.arrived.and_then(|at| {
                if still {
                    return None;
                }
                let p = progress(
                    at,
                    length(Length::Small, cx),
                    Length::Small,
                    Curve::Out,
                    window,
                    cx,
                );
                if p >= 1. {
                    place.arrived = None;
                    return None;
                }
                let mut shown = bounds;
                shown.size.height = bounds.size.height * p;
                Some(ContentMask { bounds: shown })
            });
            (offset, mask)
        };
        self.deferred = self.lead && offset != Point::default();
        let child = self.child.as_mut().expect("prepainted once");
        if self.deferred {
            let child = self.child.take().expect("prepainted once");
            window.with_element_offset(offset, |window| {
                let at = window.element_offset();
                window.defer_draw(child, at, 1, None);
            });
        } else {
            window.with_element_offset(offset, |window| {
                window.with_content_mask(mask, |window| child.prepaint(window, cx));
            });
        }
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut Option<ContentMask<Pixels>>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            window.with_content_mask(*mask, |window| child.paint(window, cx));
        }
    }
}

/// Which edge an item closes to, or draws in from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// It closes upward to its top edge, or opens downward from it (leave, arrive).
    Top,
    /// It closes back to its left edge, or draws in from it (join).
    Left,
}

/// An item shown in part, as it opens from or closes to an edge, keeping its place in the
/// layout: `shown` is how much of it shows, from 0 to 1.
pub struct Clip {
    edge: Edge,
    shown: f32,
    child: Option<AnyElement>,
}

impl Clip {
    pub fn new(edge: Edge, shown: f32, child: impl IntoElement) -> Self {
        Self {
            edge,
            shown: shown.clamp(0., 1.),
            child: Some(child.into_any_element()),
        }
    }

    /// An item leaving since `since`: it closes to `edge` on `--tm-d-small` and `--tm-ease-in`,
    /// or fades out over `--tm-d-state` under reduced motion. `None` once it has left.
    pub fn leaving(
        edge: Edge,
        since: Instant,
        child: impl IntoElement,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        if reduced(cx) {
            let p = progress(
                since,
                Duration::ZERO,
                Length::State,
                Curve::State,
                window,
                cx,
            );
            let shown = 1. - p;
            return (p < 1.).then(|| div().opacity(shown).child(child).into_any_element());
        }
        let p = progress(since, Duration::ZERO, Length::Small, Curve::In, window, cx);
        (p < 1.).then(|| Self::new(edge, 1. - p, child).into_any_element())
    }

    /// An item arriving since `since`, after `delay`: it opens from `edge` on `--tm-d-small` and
    /// `--tm-ease-out`, or fades in over `--tm-d-state` under reduced motion.
    pub fn arriving(
        edge: Edge,
        since: Instant,
        delay: Duration,
        child: impl IntoElement,
        window: &Window,
        cx: &App,
    ) -> AnyElement {
        if reduced(cx) {
            let p = progress(
                since,
                Duration::ZERO,
                Length::State,
                Curve::State,
                window,
                cx,
            );
            return if p < 1. {
                div().opacity(p).child(child).into_any_element()
            } else {
                child.into_any_element()
            };
        }
        let p = progress(since, delay, Length::Small, Curve::Out, window, cx);
        if p < 1. {
            Self::new(edge, p, child).into_any_element()
        } else {
            child.into_any_element()
        }
    }
}

impl Element for Clip {
    type RequestLayoutState = ();
    type PrepaintState = ContentMask<Pixels>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.child.as_mut().expect("laid out once");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> ContentMask<Pixels> {
        let mut shown = bounds;
        match self.edge {
            Edge::Top => shown.size.height = bounds.size.height * self.shown,
            Edge::Left => shown.size.width = bounds.size.width * self.shown,
        }
        let mask = ContentMask { bounds: shown };
        if let Some(child) = self.child.as_mut() {
            window.with_content_mask(Some(mask), |window| child.prepaint(window, cx));
        }
        mask
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        mask: &mut ContentMask<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            window.with_content_mask(Some(*mask), |window| child.paint(window, cx));
        }
    }
}

/// An item moved by a share of its own size, without changing the layout: `x` and `y` are
/// shares of its width and height, such as `-1.` for a full height up.
pub struct Shift {
    x: f32,
    y: f32,
    child: Option<AnyElement>,
}

impl Shift {
    pub fn new(x: f32, y: f32, child: impl IntoElement) -> Self {
        Self {
            x,
            y,
            child: Some(child.into_any_element()),
        }
    }
}

impl Element for Shift {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let child = self.child.as_mut().expect("laid out once");
        (child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let offset = point(bounds.size.width * self.x, bounds.size.height * self.y);
        if let Some(child) = self.child.as_mut() {
            window.with_element_offset(offset, |window| child.prepaint(window, cx));
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = self.child.as_mut() {
            child.paint(window, cx);
        }
    }
}

/// A value a [`Tick`] shows, and the one it replaced while that one rises out.
#[derive(Clone, Debug, Default)]
struct Ticked {
    value: SharedString,
    old: Option<(SharedString, Instant)>,
}

/// A number or a short phrase that changes in place (tick): the old value rises out of its box on
/// `--tm-d-small` and `--tm-ease-in` while the new one rises in on `--tm-ease-out`. While both
/// show, the box is as wide as the longer, so nothing beside it moves. Under reduced motion the
/// new value is there at once. Its text takes the look of the element around it.
#[derive(IntoElement)]
pub struct Tick {
    id: ElementId,
    value: SharedString,
}

impl Tick {
    /// `value`, under `id`, its identity in the window, which keeps the value it showed last.
    pub fn new(id: impl Into<ElementId>, value: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            value: value.into(),
        }
    }
}

impl RenderOnce for Tick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let value = self.value.clone();
        let state = window.use_keyed_state(self.id, cx, |_, _| Ticked {
            value: value.clone(),
            old: None,
        });
        let at = now(cx);
        state.update(cx, |s, _| {
            if s.value != value {
                let old = std::mem::replace(&mut s.value, value.clone());
                s.old = Some((old, at));
            }
        });
        let old = state.read(cx).old.clone();
        let Some((old, since)) = old.filter(|_| !reduced(cx)) else {
            return div().child(self.value).into_any_element();
        };
        if over(since, Duration::ZERO, Length::Small, cx) {
            state.update(cx, |s, _| s.old = None);
            return div().child(self.value).into_any_element();
        }
        let rise_out = progress(since, Duration::ZERO, Length::Small, Curve::In, window, cx);
        let rise_in = progress(since, Duration::ZERO, Length::Small, Curve::Out, window, cx);
        // How much of the old value still shows as it rises out.
        let left = 1. - rise_out;
        // The longer value holds the box's width; it takes no height.
        let long = if old.len() > self.value.len() {
            old.clone()
        } else {
            self.value.clone()
        };
        div()
            .relative()
            .overflow_hidden()
            .child(div().h(Pixels::ZERO).invisible().child(long))
            .child(Shift::new(
                0.,
                1. - rise_in,
                div().opacity(rise_in).child(self.value),
            ))
            .child(div().absolute().top_0().left_0().child(Shift::new(
                0.,
                -rise_out,
                div().opacity(left).child(old),
            )))
            .into_any_element()
    }
}

/// A size that eases from where it is drawn to a new value on `--tm-d-small` and
/// `--tm-ease-out`, such as a board column's width; at once under reduced motion. A layout keeps
/// one across frames.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tween {
    from: Pixels,
    to: Option<Pixels>,
    start: Option<Instant>,
}

impl Tween {
    /// The value to draw now for a target of `to`: a new target starts an ease from the value
    /// drawn last.
    pub fn at(&mut self, to: Pixels, window: &Window, cx: &App) -> Pixels {
        let Some(old) = self.to else {
            self.to = Some(to);
            self.from = to;
            return to;
        };
        if old != to {
            self.from = self.drawn(window, cx);
            self.to = Some(to);
            self.start = Some(now(cx));
        }
        self.drawn(window, cx)
    }

    fn drawn(&mut self, window: &Window, cx: &App) -> Pixels {
        let to = self.to.unwrap_or(self.from);
        let Some(start) = self.start.filter(|_| !reduced(cx)) else {
            return to;
        };
        let p = progress(start, Duration::ZERO, Length::Small, Curve::Out, window, cx);
        if p >= 1. {
            self.start = None;
            return to;
        }
        self.from + (to - self.from) * p
    }
}

/// The size a [`Size`] eases to: both sides, each its own [`Tween`].
pub fn size_at(
    tweens: &mut (Tween, Tween),
    to: Size<Pixels>,
    window: &Window,
    cx: &App,
) -> Size<Pixels> {
    Size {
        width: tweens.0.at(to.width, window, cx),
        height: tweens.1.at(to.height, window, cx),
    }
}

/// Which content a [`Change`] shows, and the content it replaced while that one closes.
#[derive(Clone, Debug, Default)]
struct Changed {
    key: Option<SharedString>,
    old: Option<(SharedString, Instant)>,
}

/// A region whose content changes in place (change), such as the issue pane when another issue
/// is picked: the frame stays, the old content closes upward to its top edge on
/// `--tm-d-small`, then the new content opens downward from it. Under reduced motion the old
/// content fades out over `--tm-d-state` and the new one fades in.
#[derive(IntoElement)]
pub struct Change {
    id: ElementId,
    key: SharedString,
    content: AnyElement,
    before: Option<(SharedString, AnyElement)>,
}

impl Change {
    /// `content`, the content for `key`, under `id`, its identity in the window, which keeps the
    /// key it showed last.
    pub fn new(
        id: impl Into<ElementId>,
        key: impl Into<SharedString>,
        content: impl IntoElement,
    ) -> Self {
        Self {
            id: id.into(),
            key: key.into(),
            content: content.into_any_element(),
            before: None,
        }
    }

    /// The content shown for `key` before, drawn closing while it gives way.
    pub fn before(mut self, key: impl Into<SharedString>, content: impl IntoElement) -> Self {
        self.before = Some((key.into(), content.into_any_element()));
        self
    }
}

impl RenderOnce for Change {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.key.clone();
        let state = window.use_keyed_state(self.id, cx, |_, _| Changed {
            key: Some(key.clone()),
            old: None,
        });
        let at = now(cx);
        state.update(cx, |s, _| {
            if s.key.as_ref() != Some(&key)
                && let Some(old) = s.key.replace(key.clone())
            {
                s.old = Some((old, at));
            }
        });
        let Some((old, since)) = state.read(cx).old.clone() else {
            return self.content;
        };
        let small = length(Length::Small, cx);
        let (closing, opening) = if reduced(cx) {
            (length(Length::State, cx), length(Length::State, cx))
        } else {
            (small, small)
        };
        if now(cx).saturating_duration_since(since) >= closing + opening {
            state.update(cx, |s, _| s.old = None);
            return self.content;
        }
        // First the old content closes, then the new one opens.
        if now(cx).saturating_duration_since(since) < closing
            && let Some((_, before)) = self.before.filter(|(k, _)| *k == old)
            && let Some(el) = Clip::leaving(Edge::Top, since, before, window, cx)
        {
            return el;
        }
        Clip::arriving(
            Edge::Top,
            since + closing,
            Duration::ZERO,
            self.content,
            window,
            cx,
        )
    }
}
