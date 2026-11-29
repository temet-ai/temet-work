//! The types the design system's tokens are written in (`tokens.rs`): plain values, which the
//! theme module turns into GPUI's.

use std::time::Duration;

/// A colour as `0xRRGGBBAA`, in sRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgba(pub u32);

/// A length in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Px(pub f32);

/// A cubic Bézier easing curve, as CSS writes it: `cubic-bezier(x1, y1, x2, y2)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve(pub f32, pub f32, pub f32, pub f32);

/// The design system's intents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Intent {
    None,
    Primary,
    Success,
    Warning,
    Danger,
}

/// How StatusTag draws one status: always an icon, a word and an intent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StatusView {
    /// The status as the design system names it, such as `inProgress`.
    pub name: &'static str,
    /// The word shown, unless the tag is given its own text.
    pub word: &'static str,
    /// The Blueprint icon, such as `tick-circle`.
    pub icon: &'static str,
    pub intent: Intent,
}

/// How StageTag draws one stage of an issue: its icon and name, in the default colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StageView {
    pub name: &'static str,
    /// The Blueprint icon, such as `git-merge`.
    pub icon: &'static str,
}

/// One layer of a box shadow.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    /// Drawn inside the box.
    pub inset: bool,
    pub x: Px,
    pub y: Px,
    pub blur: Px,
    pub spread: Px,
    pub colour: Rgba,
}

/// The state a part is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum State {
    Rest,
    Hover,
    Active,
    Focus,
    Disabled,
}

/// A part as the design system's stories draw it, in one variant and state: what the design
/// system's build measured on the rendered element.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// The part, as the design system names it: `Tag`, `ListRow`.
    pub component: &'static str,
    /// The classes of the element and of its part's root or nearest tm-* ancestor, sorted, such as
    /// `intent-primary minimal tm-row-end tm-status`; with the sub-element first where a part has
    /// several (`th: default`); or `default`.
    pub variant: &'static str,
    pub state: State,
    /// Fully transparent when the element has no fill.
    pub background: Rgba,
    pub text: Rgba,
    /// Border widths: top, right, bottom, left.
    pub border: [Px; 4],
    pub border_colour: Option<Rgba>,
    pub radius: Px,
    /// The rendered height. For an element whose height follows its content, it is the story's.
    pub height: Px,
    /// Top, right, bottom, left.
    pub padding: [Px; 4],
    pub font_size: Px,
    pub font_weight: f32,
    pub shadow: &'static [Shadow],
}

/// A font file the app embeds, under `app/assets/fonts/`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontFile {
    pub family: &'static str,
    pub weight: f32,
    /// Its path under `app/assets/fonts/`.
    pub file: &'static str,
    /// Its licence's path under `app/assets/fonts/`.
    pub licence: &'static str,
}

/// A value a movement's step moves a property from or to, as the design system's motion export
/// writes it: a number, such as an opacity or a length in pixels, or a word, such as `current`,
/// `auto`, `100%` (a share of the element's own size) or `bottom` (the edge a clip hides it from).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MotionValue {
    Number(f32),
    Word(&'static str),
}

/// One property of one element changing once, in one of the design system's movements.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    /// The element that moves, in words.
    pub what: &'static str,
    /// Each property it moves, and the value it moves it from.
    pub from: &'static [(&'static str, MotionValue)],
    /// Each property it moves, and the value it moves it to.
    pub to: &'static [(&'static str, MotionValue)],
    pub duration: Duration,
    pub curve: Curve,
    /// How long after the movement starts this step starts.
    pub delay: Option<Duration>,
    /// When several elements take the step one after another: the gap between them.
    pub stagger: Option<Duration>,
}

/// What a movement does under reduced motion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReducedKind {
    /// What appears or leaves fades over the given duration without moving.
    Fade,
    /// It takes its end state at once.
    Instant,
}

/// A movement under reduced motion: its kind, and the duration and curve of a fade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reduced {
    pub kind: ReducedKind,
    pub duration: Option<Duration>,
    pub curve: Option<Curve>,
}

/// For a movement the design system gives a Blueprint component: the component, and how long its
/// JavaScript waits before it unmounts the content.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BlueprintWait {
    pub component: &'static str,
    pub wait: Duration,
    pub fixed_wait: Option<Duration>,
}

/// One of the design system's movements (`MOVEMENTS` in its `ui/src/motion/movements.ts`), with
/// every token resolved: what it is for, its steps when it opens or arrives and when it closes or
/// leaves, and what it does under reduced motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Movement {
    pub name: &'static str,
    /// What it is for, as the design system says it.
    pub purpose: &'static str,
    pub open: &'static [Step],
    pub close: &'static [Step],
    pub reduced: Reduced,
    pub blueprint: Option<BlueprintWait>,
}
