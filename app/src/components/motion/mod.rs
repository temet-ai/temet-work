//! Motion played in GPUI from `MOVEMENTS`: [`Travel`], [`Clip`] (leave and join), [`Tick`],
//! [`Change`] and [`Tween`], each following its `reduced` rule under reduced motion. [`clock`]
//! times the [`marks`] and what [`grow`] builds up and reveals.

pub mod clock;
pub mod grow;
pub mod lights;
pub mod marks;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, ParentElement, Pixels, Point, RenderOnce, SharedString, Styled, Window,
    div, point,
};

use crate::theme::motion::{self as token, MotionValue, Movement, ReducedKind, Step};

/// The time now on the app's clock.
pub fn now(cx: &App) -> Instant {
    cx.background_executor().now()
}

/// Whether the person asked for reduced motion.
pub fn reduced(cx: &App) -> bool {
    cx.reduce_motion()
}

/// The steps of the movements the window plays, each by its movement's name and
/// its place among the movement's open or close steps. `theme::tests` checks that each is in the
/// export and moves what this module plays it on.
pub mod steps {
    /// travel: the item the person moved, from where it was drawn or let go.
    pub const TRAVEL_LEAD: (&str, bool, usize) = ("travel", false, 0);
    /// travel: each other item that changed place.
    pub const TRAVEL_OTHER: (&str, bool, usize) = ("travel", false, 1);
    /// travel: each item new to the layout, once the others have made room.
    pub const TRAVEL_ARRIVE: (&str, bool, usize) = ("travel", false, 2);
    /// travel: grid columns that change width.
    pub const TRAVEL_COLUMNS: (&str, bool, usize) = ("travel", false, 3);
    /// leave: each item that leaves, closing to its top edge.
    pub const LEAVE: (&str, bool, usize) = ("leave", true, 0);
    /// join: an item drawing in from its left edge.
    pub const JOIN_IN: (&str, bool, usize) = ("join", false, 0);
    /// join: an item leaving back to its left edge.
    pub const JOIN_OUT: (&str, bool, usize) = ("join", true, 0);
    /// tick: the old value rising out.
    pub const TICK_OLD: (&str, bool, usize) = ("tick", false, 0);
    /// tick: the new value rising in.
    pub const TICK_NEW: (&str, bool, usize) = ("tick", false, 1);
    /// change: the old content closing to its top edge.
    pub const CHANGE_OLD: (&str, bool, usize) = ("change", false, 0);
    /// change: the new content opening from its top edge, once the old has closed.
    pub const CHANGE_NEW: (&str, bool, usize) = ("change", false, 1);
    /// unfold: a menu opening downward from where it is asked for.
    pub const UNFOLD: (&str, bool, usize) = ("unfold", false, 0);
    /// reveal: a body growing open on its height.
    pub const REVEAL_OPEN: (&str, bool, usize) = ("reveal", false, 0);
    /// reveal: a body shrinking shut on its height.
    pub const REVEAL_SHUT: (&str, bool, usize) = ("reveal", true, 0);
    /// pane: a side pane coming in from its edge.
    pub const PANE_IN: (&str, bool, usize) = ("pane", false, 0);
    /// pane: a side pane going back to its edge.
    pub const PANE_OUT: (&str, bool, usize) = ("pane", true, 0);
    /// step: the delay between parts that build up one after another.
    pub const STEP: (&str, bool, usize) = ("step", false, 0);
    /// Every step above.
    pub const ALL: [(&str, bool, usize); 17] = [
        TRAVEL_LEAD,
        TRAVEL_OTHER,
        TRAVEL_ARRIVE,
        TRAVEL_COLUMNS,
        LEAVE,
        JOIN_IN,
        JOIN_OUT,
        TICK_OLD,
        TICK_NEW,
        CHANGE_OLD,
        CHANGE_NEW,
        UNFOLD,
        REVEAL_OPEN,
        REVEAL_SHUT,
        PANE_IN,
        PANE_OUT,
        STEP,
    ];
}

/// A step of the export's movements, as [`steps`] names it.
pub fn step((movement, close, n): (&str, bool, usize)) -> &'static Step {
    let m = token::movement(movement);
    let list = if close { m.close } else { m.open };
    list.get(n).unwrap_or_else(|| {
        panic!(
            "the {movement} movement has no {} step {n}",
            if close { "close" } else { "open" }
        )
    })
}

/// The movement a step of [`steps`] belongs to.
fn movement_of((movement, _, _): (&str, bool, usize)) -> &'static Movement {
    token::movement(movement)
}

/// When a step ends, from its movement's start: its delay, then its duration.
pub fn ends(step: &Step) -> Duration {
    step.delay.unwrap_or_default() + step.duration
}

/// How far `step` of a movement that started at `start` has got, from 0 to 1 on its curve, after
/// its delay. While it runs the window draws the next frame.
pub fn play(step: &Step, start: Instant, window: &Window, cx: &App) -> f32 {
    eased(
        step.delay.unwrap_or_default(),
        step.duration,
        step.curve,
        start,
        window,
        cx,
    )
}

fn eased(
    delay: Duration,
    duration: Duration,
    curve: token::Curve,
    start: Instant,
    window: &Window,
    cx: &App,
) -> f32 {
    let gone = now(cx).saturating_duration_since(start);
    if gone < delay {
        window.request_animation_frame();
        return 0.;
    }
    let t = (gone - delay).as_secs_f32() / duration.as_secs_f32().max(f32::EPSILON);
    if t >= 1. {
        return 1.;
    }
    window.request_animation_frame();
    token::ease(curve)(t)
}

/// How far `step` has got when a share `t` of its duration has gone, from 0 to 1, by its pace:
/// its curve, its linear legs, or a spring that settles without overshoot.
pub fn paced(step: &Step, t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    match step.pace {
        token::Pace::Curve => token::ease(step.curve)(t),
        token::Pace::Legs(legs) => legs
            .windows(2)
            .find(|pair| t <= pair[1].0)
            .map_or(1., |pair| {
                let [(t0, p0), (t1, p1)] = [pair[0], pair[1]];
                p0 + (p1 - p0) * (t - t0) / (t1 - t0).max(f32::EPSILON)
            }),
        token::Pace::Spring { .. } => {
            let x = 6. * t;
            1. - (1. + x) * (-x).exp()
        }
    }
}

/// Whether `step` of a movement that started at `start` is over.
pub fn played(step: &Step, start: Instant, cx: &App) -> bool {
    now(cx).saturating_duration_since(start) >= ends(step)
}

/// Under reduced motion, how far `movement`'s fade has got since `start`, from 0 to 1, when its
/// rule is to fade; `None` when it takes its end state at once.
fn fade(movement: &Movement, start: Instant, window: &Window, cx: &App) -> Option<f32> {
    let r = movement.reduced;
    match (r.kind, r.duration, r.curve) {
        (ReducedKind::Fade, Some(duration), Some(curve)) => {
            Some(eased(Duration::ZERO, duration, curve, start, window, cx))
        }
        _ => None,
    }
}

/// How long `movement`'s fade takes under reduced motion; nothing when it is at once.
fn fade_time(movement: &Movement) -> Duration {
    match movement.reduced {
        r if r.kind == ReducedKind::Fade => r.duration.unwrap_or_default(),
        _ => Duration::ZERO,
    }
}

/// A step's value for `property` on one side, `from` or `to`.
fn value(side: &[(&str, MotionValue)], property: &str) -> Option<MotionValue> {
    side.iter().find(|(p, _)| *p == property).map(|(_, v)| *v)
}

/// A value as a number: itself, or a share of the element's own size for a word such as `100%`.
/// `current` and other words have no number.
fn number(v: MotionValue) -> Option<f32> {
    match v {
        MotionValue::Number(n) => Some(n),
        MotionValue::Word(w) => w.strip_suffix('%')?.parse::<f32>().ok().map(|n| n / 100.),
    }
}

/// Where `property` stands a share `p` of the way through `step`; `current` stands for the
/// value it is drawn at when the step starts.
fn along(step: &Step, property: &str, p: f32, current: f32) -> f32 {
    let at =
        |side: &[(&str, MotionValue)]| value(side, property).and_then(number).unwrap_or(current);
    let (from, to) = (at(step.from), at(step.to));
    from + (to - from) * p
}

/// The edge a step clips its element to or from, and how much of the element shows a share `p`
/// of the way through it. A clip's word is the edge the element is hidden from: `bottom` closes
/// it to its top edge, `right` to its left edge; `none` shows it whole.
fn clipped(step: &Step, p: f32) -> (Edge, f32) {
    let word = |side: &[(&str, MotionValue)]| match value(side, "clip") {
        Some(MotionValue::Word(w)) => w,
        _ => "none",
    };
    let (from, to) = (word(step.from), word(step.to));
    let edge = |w: &str| if w == "right" { Edge::Left } else { Edge::Top };
    if from == "none" {
        (edge(to), 1. - p)
    } else {
        (edge(from), p)
    }
}

/// How long an item that leaves a layout takes to close (leave), or to fade under reduced
/// motion: a layout keeps it until then.
pub fn leave_time(cx: &App) -> Duration {
    time_of(steps::LEAVE, cx)
}

/// How long a closed side pane takes to go (pane).
pub fn pane_leave_time(cx: &App) -> Duration {
    time_of(steps::PANE_OUT, cx)
}

fn time_of(id: (&str, bool, usize), cx: &App) -> Duration {
    if reduced(cx) {
        fade_time(movement_of(id))
    } else {
        ends(step(id))
    }
}

/// Where each keyed item of one layout was drawn in the last frame, relative to the layout's
/// origin, so an item whose place changes travels from there. A layout keeps one across frames
/// and wraps its content in [`Places::area`] and each item in [`Travel`].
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

/// Whether an item that came into a layout at `at` has finished arriving: travel's step for an
/// item new to the layout, which waits for the others to make room.
fn arrived(at: Instant, cx: &App) -> bool {
    played(step(steps::TRAVEL_ARRIVE), at, cx)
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

/// One item of a layout that travels when its place changes. An item the person moved (`lead`)
/// goes over the others, and a new item opens downward once the others have made room. Under
/// reduced motion it takes its new place at once and fades in.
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
        let fade = {
            let mut inner = places.0.borrow_mut();
            let place = inner.items.get(&key);
            if place.is_none() && inner.changed {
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
                .and_then(|at| fade(movement_of(steps::TRAVEL_ARRIVE), at, window, cx))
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
        let (offset, mask, leading) = {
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
                place.placed = true;
                place.laid = rel;
                place.drawn = rel;
            }
            if let (true, Some(from)) = (self.lead, self.from.take()) {
                place.moving = Some((from - origin - rel, now(cx), true));
            } else if place.laid != rel && changed {
                place.moving = Some((place.drawn - rel, now(cx), self.lead));
            }
            place.laid = rel;
            place.frame = frame;
            let mut offset = Point::default();
            if let Some((from, start, lead)) = place.moving {
                let travel = step(if lead {
                    steps::TRAVEL_LEAD
                } else {
                    steps::TRAVEL_OTHER
                });
                let p = if still {
                    1.
                } else {
                    play(travel, start, window, cx)
                };
                if p >= 1. {
                    place.moving = None;
                } else {
                    offset = point(
                        Pixels::from(along(travel, "translateX", p, f32::from(from.x))),
                        Pixels::from(along(travel, "translateY", p, f32::from(from.y))),
                    );
                }
            }
            place.drawn = rel + offset;
            let leading = place.moving.is_some_and(|(_, _, lead)| lead);
            let mask = place.arrived.and_then(|at| {
                if still {
                    return None;
                }
                let arrive = step(steps::TRAVEL_ARRIVE);
                let p = play(arrive, at, window, cx);
                if p >= 1. {
                    place.arrived = None;
                    return None;
                }
                Some(ContentMask {
                    bounds: shown_part(bounds, clipped(arrive, p)),
                })
            });
            (offset, mask, leading)
        };
        self.deferred = leading && offset != Point::default();
        let child = self.child.as_mut().expect("prepainted once");
        if self.deferred {
            let child = self.child.take().expect("prepainted once");
            window.with_element_offset(offset, |window| {
                let at = window.element_offset();
                let clip = window.content_mask();
                window.defer_draw(child, at, 1, Some(clip));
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
    /// It goes back to its right edge, or comes in from it (pane).
    Right,
}

/// How much of a clipped item answers the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reach {
    /// The part that shows.
    Shown,
    /// All of it, from its first frame.
    Whole,
    /// None of it, so what lies under it answers.
    Nothing,
}

/// An item shown in part, as it opens from or closes to an edge, keeping its place in the
/// layout: `shown` is how much of it shows, from 0 to 1.
pub struct Clip {
    edge: Edge,
    shown: f32,
    reach: Reach,
    child: Option<AnyElement>,
}

impl Clip {
    pub fn new(edge: Edge, shown: f32, child: impl IntoElement) -> Self {
        Self {
            edge,
            shown: shown.clamp(0., 1.),
            reach: Reach::Shown,
            child: Some(child.into_any_element()),
        }
    }

    /// A side pane coming in from its right edge since `since`, all of it in reach at once, or
    /// `leaving` back to it, none of it in reach. Under reduced motion it fades. `None` once a
    /// leaving pane has gone.
    pub fn pane(
        leaving: bool,
        since: Instant,
        child: impl IntoElement + Styled,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let id = if leaving {
            steps::PANE_OUT
        } else {
            steps::PANE_IN
        };
        let still = reduced(cx);
        let p = if still {
            fade(movement_of(id), since, window, cx).unwrap_or(1.)
        } else {
            play(step(id), since, window, cx)
        };
        if p >= 1. {
            return (!leaving).then(|| child.into_any_element());
        }
        let shown = if leaving { 1. - p } else { p };
        let mut clip = if still {
            Self::new(Edge::Right, 1., child.opacity(shown))
        } else {
            Self::new(Edge::Right, shown, child)
        };
        clip.reach = if leaving {
            Reach::Nothing
        } else {
            Reach::Whole
        };
        Some(clip.into_any_element())
    }

    /// An item playing one of the clip steps of [`steps`] since `since`: closing to an edge or
    /// opening from one, or under reduced motion fading or taking its end state at once. `None`
    /// once a closing item has gone.
    pub fn playing(
        id: (&str, bool, usize),
        since: Instant,
        child: impl IntoElement,
        window: &Window,
        cx: &App,
    ) -> Option<AnyElement> {
        let step = step(id);
        let closes = !matches!(value(step.to, "clip"), Some(MotionValue::Word("none")));
        if reduced(cx) {
            return match fade(movement_of(id), since, window, cx) {
                Some(p) if p < 1. => {
                    let shown = if closes { 1. - p } else { p };
                    Some(div().opacity(shown).child(child).into_any_element())
                }
                _ if closes => None,
                _ => Some(child.into_any_element()),
            };
        }
        let p = play(step, since, window, cx);
        match (p >= 1., closes) {
            (true, true) => None,
            (true, false) => Some(child.into_any_element()),
            (false, _) => {
                let (edge, shown) = clipped(step, p);
                Some(Self::new(edge, shown, child).into_any_element())
            }
        }
    }
}

/// The part of `bounds` that shows when it is clipped to `edge` with a share `shown` left.
fn shown_part(bounds: Bounds<Pixels>, (edge, shown): (Edge, f32)) -> Bounds<Pixels> {
    let mut part = bounds;
    match edge {
        Edge::Top => part.size.height = bounds.size.height * shown,
        Edge::Left => part.size.width = bounds.size.width * shown,
        Edge::Right => {
            part.size.width = bounds.size.width * shown;
            part.origin.x = bounds.right() - part.size.width;
        }
    }
    part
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
        let mask = ContentMask {
            bounds: shown_part(bounds, (self.edge, self.shown)),
        };
        let reach = match self.reach {
            Reach::Shown => mask,
            Reach::Whole => ContentMask { bounds },
            Reach::Nothing => ContentMask {
                bounds: shown_part(bounds, (self.edge, 0.)),
            },
        };
        if let Some(child) = self.child.as_mut() {
            window.with_content_mask(Some(reach), |window| child.prepaint(window, cx));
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

/// A number or a short phrase that changes in place (tick): the old value rises out of its box
/// while the new one rises in, in a box as wide as the longer, or as tick's reduced rule says.
/// Its text takes the look of the element around it.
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
        let Some((old, since)) = state.read(cx).old.clone() else {
            return div().child(self.value).into_any_element();
        };
        let (out_step, in_step) = (step(steps::TICK_OLD), step(steps::TICK_NEW));
        let still = reduced(cx);
        let done = if still {
            fade(movement_of(steps::TICK_NEW), since, window, cx).is_none_or(|p| p >= 1.)
        } else {
            played(out_step, since, cx) && played(in_step, since, cx)
        };
        if done {
            state.update(cx, |s, _| s.old = None);
            return div().child(self.value).into_any_element();
        }
        let (old_y, old_shown, new_y, new_shown) = if still {
            let p = fade(movement_of(steps::TICK_NEW), since, window, cx).unwrap_or(1.);
            (0., 1. - p, 0., p)
        } else {
            let out = play(out_step, since, window, cx);
            let rise = play(in_step, since, window, cx);
            (
                along(out_step, "translateY", out, 0.),
                along(out_step, "opacity", out, 1.),
                along(in_step, "translateY", rise, 0.),
                along(in_step, "opacity", rise, 1.),
            )
        };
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
                new_y,
                div().opacity(new_shown).child(self.value),
            ))
            .child(div().absolute().top_0().left_0().child(Shift::new(
                0.,
                old_y,
                div().opacity(old_shown).child(old),
            )))
            .into_any_element()
    }
}

/// A size that eases from where it is drawn to a new value, as travel's step for grid columns
/// that change width says, such as a board column's width; at once under reduced motion, which
/// makes a change of size at once. A layout keeps one across frames.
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
        let p = play(step(steps::TRAVEL_COLUMNS), start, window, cx);
        if p >= 1. {
            self.start = None;
            return to;
        }
        self.from + (to - self.from) * p
    }
}

/// Which content a [`Change`] shows, and the content it replaced while that one closes.
#[derive(Clone, Debug, Default)]
struct Changed {
    key: Option<SharedString>,
    old: Option<(SharedString, Instant)>,
}

/// A region whose content changes in place (change), such as the issue pane when another issue
/// is picked: the old content closes upward to its top edge, then the new opens downward from it.
/// Under reduced motion each fades.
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

    /// How long the old content takes to close: a key picked within it leaves the old one
    /// closing.
    pub fn closing(cx: &App) -> Duration {
        Self::times(cx).0
    }

    /// How long the old content closes, and how long the whole change takes.
    fn times(cx: &App) -> (Duration, Duration) {
        let (old_step, new_step) = (step(steps::CHANGE_OLD), step(steps::CHANGE_NEW));
        if reduced(cx) {
            let f = fade_time(movement_of(steps::CHANGE_NEW));
            (f, f + f)
        } else {
            (ends(old_step), ends(old_step).max(ends(new_step)))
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
        let still = reduced(cx);
        let (closing, total) = Self::times(cx);
        state.update(cx, |s, _| {
            if s.key.as_ref() != Some(&key) {
                let shown = s.key.replace(key.clone());
                let closing_now = s
                    .old
                    .as_ref()
                    .is_some_and(|(_, since)| at.saturating_duration_since(*since) < closing);
                if !closing_now && let Some(old) = shown {
                    s.old = Some((old, at));
                }
            }
        });
        let Some((old, since)) = state.read(cx).old.clone() else {
            return self.content;
        };
        let gone = now(cx).saturating_duration_since(since);
        if gone >= total {
            state.update(cx, |s, _| s.old = None);
            return self.content;
        }
        if gone < closing
            && let Some((_, before)) = self.before.filter(|(k, _)| *k == old)
            && let Some(el) = Clip::playing(steps::CHANGE_OLD, since, before, window, cx)
        {
            return el;
        }
        let start = if still { since + closing } else { since };
        Clip::playing(steps::CHANGE_NEW, start, self.content, window, cx)
            .unwrap_or_else(|| div().into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step's property and its value on one side, as a word or a number.
    fn has(side: &[(&str, MotionValue)], property: &str) -> Option<MotionValue> {
        value(side, property)
    }

    #[test]
    fn every_step_the_window_plays_is_in_the_export_and_moves_what_it_plays() {
        for id in steps::ALL {
            let s = step(id);
            assert!(!s.duration.is_zero(), "{id:?} takes no time");
        }
        let word = |w: &'static str| Some(MotionValue::Word(w));
        for id in [steps::TRAVEL_LEAD, steps::TRAVEL_OTHER] {
            let s = step(id);
            assert_eq!(has(s.from, "translateX"), word("current"), "{id:?}");
            assert_eq!(
                has(s.to, "translateY"),
                Some(MotionValue::Number(0.)),
                "{id:?}"
            );
        }
        for (id, from, to) in [
            (steps::TRAVEL_ARRIVE, "bottom", "none"),
            (steps::LEAVE, "none", "bottom"),
            (steps::JOIN_IN, "right", "none"),
            (steps::JOIN_OUT, "none", "right"),
            (steps::CHANGE_OLD, "none", "bottom"),
            (steps::CHANGE_NEW, "bottom", "none"),
            (steps::UNFOLD, "bottom", "none"),
        ] {
            let s = step(id);
            assert_eq!(has(s.from, "clip"), word(from), "{id:?}");
            assert_eq!(has(s.to, "clip"), word(to), "{id:?}");
        }
        assert!(has(step(steps::TRAVEL_COLUMNS).to, "width").is_some());
        assert_eq!(has(step(steps::REVEAL_OPEN).to, "height"), word("auto"));
        assert_eq!(has(step(steps::REVEAL_SHUT).to, "height"), word("rest"));
        assert_eq!(
            has(step(steps::PANE_IN).from, "translateX"),
            has(step(steps::PANE_OUT).to, "translateX"),
        );
        for id in [steps::TICK_OLD, steps::TICK_NEW] {
            let s = step(id);
            assert!(has(s.to, "translateY").is_some() && has(s.to, "opacity").is_some());
        }
    }

    #[test]
    fn a_step_is_read_from_its_values() {
        let out = step(steps::TICK_OLD);
        assert_eq!(along(out, "translateY", 1., 0.), -1.);
        assert_eq!(along(out, "opacity", 1., 1.), 0.);
        let rise = step(steps::TICK_NEW);
        assert_eq!(along(rise, "translateY", 0., 0.), 1.);
        assert_eq!(
            along(step(steps::TRAVEL_OTHER), "translateX", 0.25, 40.),
            30.
        );
        assert_eq!(clipped(step(steps::LEAVE), 0.25), (Edge::Top, 0.75));
        assert_eq!(clipped(step(steps::JOIN_IN), 0.25), (Edge::Left, 0.25));
        let (old, new) = (step(steps::CHANGE_OLD), step(steps::CHANGE_NEW));
        assert!(new.delay.unwrap_or_default() >= old.duration);
    }
}
