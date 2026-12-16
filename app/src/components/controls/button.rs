//! Button: an action, as text, an icon, or both, in a variant, an intent and a size.

use std::rc::Rc;

use gpui::{
    App, ClickEvent, ElementId, FocusHandle, InteractiveElement, IntoElement, ParentElement,
    PathBuilder, Pixels, RenderOnce, SharedString, StatefulInteractiveElement, Styled, Window,
    canvas, div, point,
};

use crate::components::labels::icon::{Icon, IconName};
use crate::components::look::{box_of, focus_line, type_of};
use crate::components::overlays::tooltip::Tooltip;
use crate::theme::look::{self, Look, State};
use crate::theme::{Intent, colour, size};

/// How the button is drawn: a filled button, text only, or an outline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Variant {
    #[default]
    Solid,
    Minimal,
    Outlined,
}

/// The button's size: medium, or small, as a check's plus and minus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Size {
    Small,
    #[default]
    Medium,
}

type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    text: Option<SharedString>,
    icon: Option<IconName>,
    intent: Intent,
    variant: Variant,
    size: Size,
    attention: bool,
    disclosure: bool,
    holds_place: bool,
    quiet_edge: bool,
    program: bool,
    disabled: bool,
    loading: bool,
    focus: Option<FocusHandle>,
    tooltip: Option<SharedString>,
    on_click: Option<OnClick>,
}

impl Button {
    /// A button. `id` is its identity in the window, as React's `key`.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            text: None,
            icon: None,
            intent: Intent::None,
            variant: Variant::Solid,
            size: Size::Medium,
            attention: false,
            disclosure: false,
            holds_place: false,
            quiet_edge: false,
            program: false,
            disabled: false,
            loading: false,
            focus: None,
            tooltip: None,
            on_click: None,
        }
    }

    /// The compact icon button for a stage's program.
    pub fn program(mut self) -> Self {
        self.program = true;
        self
    }

    /// A Tooltip on the button, such as an icon button's name: SideNav's "Collapse".
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    /// The action, such as Overturn.
    pub fn text(mut self, text: impl Into<SharedString>) -> Self {
        self.text = Some(text.into());
        self
    }

    pub fn icon(mut self, icon: IconName) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn intent(mut self, intent: Intent) -> Self {
        self.intent = intent;
        self
    }

    pub fn variant(mut self, variant: Variant) -> Self {
        self.variant = variant;
        self
    }

    pub fn size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }

    /// A small outlined button in the attention colour, its text, icon and border, as
    /// AttentionButton draws it, for an action with an icon such as HoldControl's Resume.
    pub fn attention(mut self, attention: bool) -> Self {
        self.attention = attention;
        self
    }

    /// The head of something that opens and closes, such as a board's lane: its text bold, in
    /// the text colour.
    pub fn disclosure(mut self, disclosure: bool) -> Self {
        self.disclosure = disclosure;
        self
    }

    /// Hidden, holding the place the button takes, so what is beside it lines up whether it
    /// shows or not.
    pub fn holds_place(mut self, holds_place: bool) -> Self {
        self.holds_place = holds_place;
        self
    }

    /// Draws an outlined button's edge in the quiet edge colour, as the rules between rows are,
    /// for a choice among several beside it.
    pub fn quiet_edge(mut self, quiet_edge: bool) -> Self {
        self.quiet_edge = quiet_edge;
        self
    }

    /// Draws it disabled: it takes no click.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Shows a spinner in place of its text and icon, at the same size, and takes no click, as
    /// while what it started is under way.
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// The focus the button holds when the person moves to it, so the focus can be put back on
    /// it, as on the button that opened a menu once the dialog its item opened has closed.
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// The button's measured look in `state`. A small button has the small button's height,
/// padding and type (`.bp6-small`) and its variant's colours.
fn button_look(cx: &App, variant: Variant, intent: Intent, size: Size, state: State) -> Look {
    let look = variant_look(cx, variant, intent, state);
    match size {
        Size::Medium => look,
        Size::Small => {
            let small = look::get(cx, "Button", "small", state);
            Look {
                height: small.height,
                padding: small.padding,
                font_size: small.font_size,
                ..look
            }
        }
    }
}

/// A disabled button's look, from its look at rest: no shadow and the disabled text colour, a
/// faint fill on a solid button, no fill on a minimal or outlined one, and an outlined one's
/// border in the default border colour.
pub(crate) fn disabled_look(cx: &App, variant: Variant, intent: Intent, size: Size) -> Look {
    if (variant, intent) == (Variant::Solid, Intent::Primary) {
        let look = button_look(cx, variant, intent, size, State::Disabled);
        return Look {
            shadow: Vec::new(),
            ..look
        };
    }
    let rest = button_look(cx, variant, intent, size, State::Rest);
    let (background, border_colour) = match variant {
        Variant::Solid => (colour::disabled_fill(cx), rest.border_colour),
        Variant::Minimal => (gpui::transparent_black(), rest.border_colour),
        Variant::Outlined => (gpui::transparent_black(), Some(colour::border(cx))),
    };
    Look {
        background,
        text: colour::disabled_text(cx),
        border_colour,
        shadow: Vec::new(),
        ..rest
    }
}

/// Blueprint's spinner at the icon size, in place of a busy button's text: a faint ring and a
/// quarter of it drawn from the top, as `.bp6-spinner` with no value draws it standing still.
pub(crate) fn spinner(cx: &App) -> impl IntoElement {
    let head = colour::spinner(cx).1;
    spinner_at(cx, size::icon(cx), head)
}

/// Blueprint's spinner standing still at `side`, its moving arc in `head`: the ring and the arc
/// scale with the side, as Blueprint's view box does (`Spinner size={12} intent="primary"` in
/// SideNav's agent rows).
pub(crate) fn spinner_at(cx: &App, side: Pixels, head: gpui::Hsla) -> impl IntoElement {
    let (radius, width) = size::spinner(cx);
    let scale = side / size::icon(cx);
    let (radius, width) = (radius * scale, width * scale);
    let track = colour::spinner(cx).0;
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let centre = bounds.center();
            let radii = point(radius, radius);
            let top = point(centre.x, centre.y - radius);
            let mut ring = PathBuilder::stroke(width);
            ring.move_to(top);
            ring.arc_to(
                radii,
                Pixels::ZERO,
                false,
                true,
                point(centre.x, centre.y + radius),
            );
            ring.arc_to(radii, Pixels::ZERO, false, true, top);
            if let Ok(path) = ring.build() {
                window.paint_path(path, track);
            }
            let mut arc = PathBuilder::stroke(width);
            arc.move_to(top);
            arc.arc_to(
                radii,
                Pixels::ZERO,
                false,
                true,
                point(centre.x + radius, centre.y),
            );
            if let Ok(path) = arc.build() {
                window.paint_path(path, head);
            }
        },
    )
    .size(side)
}

/// The medium button's measured look in a variant, intent and state.
fn variant_look(cx: &App, variant: Variant, intent: Intent, state: State) -> Look {
    match (variant, intent) {
        (Variant::Solid, Intent::None) => look::get(cx, "Button", "default", state),
        (Variant::Solid, Intent::Primary) => look::get(cx, "Button", "intent-primary", state),
        (Variant::Solid, Intent::Success) => look::get(cx, "Button", "intent-success", state),
        (Variant::Solid, Intent::Warning) => look::get(cx, "Button", "intent-warning", state),
        (Variant::Solid, Intent::Danger) => look::get(cx, "Button", "intent-danger", state),
        (Variant::Minimal, Intent::None) => look::get(cx, "Button", "minimal", state),
        (Variant::Minimal, Intent::Primary) => {
            look::get(cx, "Button", "intent-primary minimal", state)
        }
        (Variant::Minimal, Intent::Success) => {
            look::get(cx, "Button", "intent-success minimal", state)
        }
        (Variant::Minimal, Intent::Warning) => {
            look::get(cx, "Button", "intent-warning minimal", state)
        }
        (Variant::Minimal, Intent::Danger) => {
            look::get(cx, "Button", "intent-danger minimal", state)
        }
        (Variant::Outlined, Intent::None) => look::get(cx, "Button", "outlined", state),
        (Variant::Outlined, Intent::Primary) => {
            look::get(cx, "Button", "intent-primary outlined", state)
        }
        (Variant::Outlined, Intent::Success) => {
            look::get(cx, "Button", "intent-success outlined", state)
        }
        (Variant::Outlined, Intent::Warning) => {
            look::get(cx, "Button", "intent-warning outlined", state)
        }
        (Variant::Outlined, Intent::Danger) => {
            look::get(cx, "Button", "intent-danger outlined", state)
        }
    }
}

impl RenderOnce for Button {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let tip_id = SharedString::from(format!("{}-tip", self.id));
        let off = self.disabled || self.loading;
        let attention = self.attention && !off;
        let look_in = |state| {
            if attention {
                look::get(cx, "AttentionButton", "outlined small", state)
            } else {
                button_look(cx, self.variant, self.intent, self.size, state)
            }
        };
        let mut rest = if off {
            disabled_look(cx, self.variant, self.intent, self.size)
        } else {
            look_in(State::Rest)
        };
        if self.quiet_edge && self.variant == Variant::Outlined && !off {
            let edge = colour::edge_quiet(cx);
            rest.border_colour = rest.border_colour.map(|_| edge);
            for shadow in &mut rest.shadow {
                shadow.color = edge;
            }
        }
        let hover = look_in(State::Hover);
        let active = look_in(State::Active);
        let selector = format!("{}", self.id);
        let icon_only = self.text.is_none();
        let intent = self.intent;
        let icon = self.icon.map(|icon| match (intent, off) {
            _ if attention => Icon::new(icon).color(rest.text),
            (Intent::None, false) => Icon::new(icon).color(colour::muted(cx)),
            _ => Icon::new(icon),
        });
        let mut button = box_of(type_of(div().id(self.id), &rest), &rest)
            .debug_selector(|| selector)
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(size::button_gap(cx))
            .h(rest.height)
            .min_w(rest.height);
        if self.loading {
            button = button
                .child(
                    div()
                        .flex()
                        .gap(size::button_gap(cx))
                        .invisible()
                        .children(icon)
                        .children(self.text),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(spinner(cx)),
                );
        } else {
            button = button.children(icon).children(self.text);
        }
        if !off {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(hover.background).text_color(hover.text))
                .active(move |style| style.bg(active.background));
        }
        if icon_only {
            button = button.px(gpui::Pixels::ZERO);
        }
        if self.program {
            let (width, height) = size::stage_program_button(cx);
            button = button.w(width).min_w(width).h(height);
        }
        if self.disclosure {
            let head = look::get(
                cx,
                "StageBoard",
                "minimal tm-board-lane-label tm-disclosure-head",
                State::Rest,
            );
            button = button.font_weight(head.font_weight).text_color(head.text);
        }
        if self.holds_place {
            button = button.invisible();
        }
        if let Some(focus) = &self.focus {
            let mut line = rest.shadow.clone();
            line.extend(focus_line(cx, false));
            button = button
                .track_focus(focus)
                .focus_visible(move |style| style.shadow(line));
        }
        if let Some(handler) = self.on_click.filter(|_| !off) {
            button = button.on_click(move |event, window, cx| handler(event, window, cx));
        }
        match self.tooltip {
            Some(text) => Tooltip::new(tip_id, text)
                .compact(true)
                .child(button)
                .into_any_element(),
            None => button.into_any_element(),
        }
    }
}
