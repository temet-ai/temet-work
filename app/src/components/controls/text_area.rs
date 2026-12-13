//! TextArea: a field of several lines, such as a check's done-when or the reason for overturning
//! a decision. Its text is edited by gpui-component's multi-line input, held in the window
//! between frames under the field's id.

use std::rc::Rc;

use gpui::{
    App, AppContext, Context, ElementId, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, RenderOnce, SharedString, Styled, Subscription, Window, div, px,
};
use gpui_base::input::InputBaseState;
use gpui_component::input::{InputEvent, InputModeKind, Textarea, TextareaState};
use gpui_component::{Sizable, Size};

use crate::components::look::{box_of, code, type_of};
use crate::theme::look::{self, Look, State};
use crate::theme::text;

/// Called with a field's text each time the person changes it.
pub(crate) type OnChange = Rc<dyn Fn(&SharedString, &mut Window, &mut App)>;

/// A field's input between frames, and the handler its changes go to: the one the field was
/// last drawn with.
pub(crate) struct Field<M: InputModeKind> {
    pub(crate) input: Entity<InputBaseState<M>>,
    on_change: Option<OnChange>,
    on_enter: Option<OnChange>,
    _change: Subscription,
}

impl<M: InputModeKind> Field<M> {
    /// The field held under `id`, made with `make` the first time it is drawn. Each frame it
    /// takes `on_change`, and `value` when the field's text is not already that.
    pub(crate) fn keyed(
        id: ElementId,
        value: Option<SharedString>,
        on_change: (Option<OnChange>, Option<OnChange>),
        window: &mut Window,
        cx: &mut App,
        make: impl FnOnce(&mut Window, &mut Context<InputBaseState<M>>) -> InputBaseState<M>,
    ) -> Entity<InputBaseState<M>> {
        let start = value.clone().unwrap_or_default();
        let field = window.use_keyed_state(id, cx, |window, cx: &mut Context<Self>| {
            let input = cx.new(|cx| make(window, cx).default_value(start));
            let change = cx.subscribe_in(
                &input,
                window,
                |this: &mut Self, input, event: &InputEvent, window, cx| {
                    let handler = match event {
                        InputEvent::Change => this.on_change.clone(),
                        InputEvent::PressEnter { .. } => this.on_enter.clone(),
                        _ => None,
                    };
                    if let Some(handler) = handler {
                        let text = input.read(cx).value();
                        handler(&text, window, cx);
                    }
                },
            );
            Self {
                input,
                on_change: None,
                on_enter: None,
                _change: change,
            }
        });
        let (on_change, on_enter) = on_change;
        field.update(cx, |f, _| {
            f.on_change = on_change;
            f.on_enter = on_enter;
        });
        let input = field.read(cx).input.clone();
        if let Some(value) = value
            && input.read(cx).value() != value
        {
            input.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        input
    }
}

/// The room gpui-base's text editor keeps free at the right of a wrapped line (its private
/// `RIGHT_MARGIN`), so the field's lines wrap where a browser's text area wraps them.
const WRAP_MARGIN: f32 = 10.;

/// How far gpui-component's smallest input already pads its text from the field's edges, at
/// the sides and at the top and bottom; the field's box pads the rest.
pub(crate) fn inner_pad() -> (gpui::Pixels, gpui::Pixels) {
    (Size::XSmall.input_px(), Size::XSmall.input_py())
}

/// A field's box in its look, less the padding the input draws inside it.
pub(crate) fn field_box<E: Styled>(el: E, look: &Look) -> E {
    let (side, top) = inner_pad();
    box_of(type_of(el, look), look)
        .pt(look.padding.top - top)
        .pb(look.padding.bottom - top)
        .pl(look.padding.left - side)
        .pr(look.padding.right - side)
}

#[derive(IntoElement)]
pub struct TextArea {
    id: ElementId,
    value: Option<SharedString>,
    default_value: SharedString,
    fill: bool,
    auto_resize: bool,
    disabled: bool,
    code: bool,
    focus: Option<Rc<std::cell::RefCell<Option<gpui::FocusHandle>>>>,
    rows: usize,
    on_change: Option<OnChange>,
}

impl TextArea {
    /// A field. `id` is its identity in the window, which keeps its text and caret between
    /// frames.
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            value: None,
            default_value: SharedString::default(),
            fill: false,
            auto_resize: false,
            disabled: false,
            code: false,
            focus: None,
            rows: 2,
            on_change: None,
        }
    }

    /// The text, kept by the caller from `on_change`: when it differs from the field's, the
    /// field shows it.
    pub fn value(mut self, value: impl Into<SharedString>) -> Self {
        self.value = Some(value.into());
        self
    }

    /// The text the field starts with, when the caller does not keep it.
    pub fn default_value(mut self, value: impl Into<SharedString>) -> Self {
        self.default_value = value.into();
        self
    }

    pub fn focus_handle(
        mut self,
        focus: Rc<std::cell::RefCell<Option<gpui::FocusHandle>>>,
    ) -> Self {
        self.focus = Some(focus);
        self
    }

    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    /// Takes the full width of its container.
    pub fn fill(mut self, fill: bool) -> Self {
        self.fill = fill;
        self
    }

    /// Grows and shrinks with its text, one line at least; otherwise it is two lines tall.
    pub fn auto_resize(mut self, auto_resize: bool) -> Self {
        self.auto_resize = auto_resize;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The text in the code face, as RefineDialog's proven-by.
    pub fn code(mut self, code: bool) -> Self {
        self.code = code;
        self
    }

    /// Called with the text each time the person changes it.
    pub fn on_change(
        mut self,
        handler: impl Fn(&SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for TextArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let auto = self.auto_resize;
        let value = self
            .value
            .or(Some(self.default_value).filter(|v| !v.is_empty()));
        let input: Entity<TextareaState> = Field::keyed(
            self.id.clone(),
            value,
            (self.on_change, None),
            window,
            cx,
            move |window, cx| {
                let state = TextareaState::new(window, cx);
                if auto {
                    state.auto_grow(1, usize::MAX)
                } else {
                    state.rows(self.rows)
                }
            },
        );
        if let Some(handle) = self.focus {
            *handle.borrow_mut() = Some(input.read(cx).focus_handle(cx));
        }
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let state = if self.disabled {
            State::Disabled
        } else if focused {
            State::Focus
        } else {
            State::Rest
        };
        let look = match state {
            State::Disabled => look::get(cx, "InputGroup", "default", State::Disabled),
            State::Focus => look::get(cx, "TextArea", "fill", State::Focus),
            _ => look::get(cx, "TextArea", "fill", State::Rest),
        };
        let mut field = Textarea::new(&input)
            .appearance(false)
            .with_size(Size::XSmall)
            .disabled(self.disabled)
            .text_color(look.text)
            .text_size(look.font_size)
            .font_family(text::family(cx))
            .line_height(text::line_height(cx));
        if self.code {
            field = code(field, cx);
        }
        let selector = format!("{}", self.id);
        let mut el = field_box(div().id(self.id), &look)
            .debug_selector(|| selector)
            .min_w_0();
        if self.fill {
            el = el.w_full();
        }
        el.flex()
            .flex_col()
            .child(div().mr(-px(WRAP_MARGIN)).child(field))
    }
}
