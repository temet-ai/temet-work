//! StageEditor: one stage's program, settings and brief, opened by a person.

use crate::components::controls::{
    button::{Button, Size, Variant},
    form_group::FormGroup,
    segmented_control::{SegmentedControl, SegmentedControlOption},
    select_field::SelectField,
    text_area::TextArea,
};
use crate::components::labels::{
    icon::IconName,
    text::{Text, TextRole},
};
use crate::components::overlays::menu_divider::MenuDivider;
use crate::components::overlays::stack;
use crate::stage_edit::EditorFacts;
use crate::theme::{Intent, space};
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    div, px,
};
use std::rc::Rc;

type Compare = Rc<dyn Fn(&mut Window, &mut App)>;

type Change = Rc<dyn Fn(&str, &str, bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct StageEditor {
    id: SharedString,
    facts: EditorFacts,
    change: Change,
    compare: Option<Compare>,
}

impl StageEditor {
    pub fn new(
        id: impl Into<SharedString>,
        facts: EditorFacts,
        change: impl Fn(&str, &str, bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            facts,
            change: Rc::new(change),
            compare: None,
        }
    }
}

/// The brief as it was before the person typed in it, and as they left it.
#[derive(Default)]
struct Typed {
    before: Option<String>,
    now: String,
}

impl Typed {
    /// Takes the brief on show: one the person did not type is what there is to go back to.
    fn read(&mut self, brief: &str) {
        if self.before.is_none() || self.now != brief {
            self.before = Some(brief.to_string());
            self.now = brief.to_string();
        }
    }

    fn changed(&self) -> bool {
        self.before
            .as_ref()
            .is_some_and(|before| *before != self.now)
    }

    fn put_back(&mut self) -> Option<String> {
        let before = self.before.clone().filter(|before| *before != self.now)?;
        self.now = before.clone();
        Some(before)
    }
}

impl StageEditor {
    pub fn on_compare(mut self, handler: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.compare = Some(Rc::new(handler));
        self
    }
}

impl RenderOnce for StageEditor {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let f = &self.facts;
        let value = |field: &str| f.fields.get(field).cloned().unwrap_or_default();
        let field_id =
            |field: &str| SharedString::from(format!("editor-{}-{}-{field}", self.id, f.stage));
        let program = if f.workflow { "program" } else { "runtime" };
        let runtime = value(program);
        let offer = f.offers.iter().find(|o| o.runtime == runtime);
        let programs = f.offers.iter().map(|o| {
            let change = self.change.clone();
            let runtime = o.runtime.clone();
            Button::new(SharedString::from(format!(
                "{}-{runtime}",
                field_id(program)
            )))
            .icon(if runtime == "codex" {
                IconName::Code
            } else {
                IconName::Console
            })
            .text(runtime.clone())
            .size(Size::Small)
            .variant(Variant::Outlined)
            .intent(if runtime == value(program) {
                Intent::Primary
            } else {
                Intent::None
            })
            .on_click(move |_, window, cx| change(program, &runtime, false, window, cx))
        });
        let mut left = div().flex().flex_col().min_w_0().flex_1().child(
            FormGroup::new()
                .label("Program")
                .help(f.sources.get(program).cloned().unwrap_or_default())
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap(space::s2(cx))
                        .children(programs),
                ),
        );
        for (key, label) in [
            ("agent", "Agent"),
            ("reviewers", "Reviewers"),
            ("model", "Model"),
        ] {
            if !f.fields.contains_key(key) {
                continue;
            }
            let options = if key == "model" {
                offer
                    .map(|o| {
                        o.models
                            .iter()
                            .filter(|m| !m.contains('*'))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                vec![value(key)]
            };
            let change = self.change.clone();
            let field = SelectField::new(
                field_id(key),
                value(key),
                options,
                move |v, typed, window, cx| change(key, v, typed, window, cx),
            );
            let mut group = FormGroup::new().label(label).child(field);
            if let Some(source) = f.sources.get(key) {
                group = group.help(source.clone());
            }
            left = left.child(group);
        }
        let efforts = if f.workflow {
            vec!["low", "medium", "high", "xhigh", "max"]
                .into_iter()
                .map(String::from)
                .collect()
        } else {
            offer.map(|o| o.efforts.clone()).unwrap_or_default()
        };
        let options = std::iter::once(String::new())
            .chain(efforts)
            .map(|e| SegmentedControlOption {
                label: if e.is_empty() {
                    "default".into()
                } else {
                    e.clone().into()
                },
                value: e.into(),
            })
            .collect();
        let change = self.change.clone();
        left = left.child(
            FormGroup::new()
                .label("Effort")
                .help(f.sources.get("effort").cloned().unwrap_or_default())
                .child(
                    SegmentedControl::new(field_id("effort"), options)
                        .value(value("effort"))
                        .intent(Intent::Primary)
                        .on_value_change(move |v, window, cx| {
                            change("effort", v, false, window, cx)
                        }),
                ),
        );
        let extra = [
            ("waits_for", "Waits for"),
            ("on_revise", "On revise"),
            ("continues", "Continues"),
            ("rounds", "Rounds"),
        ];
        if extra.iter().any(|(key, _)| f.fields.contains_key(*key)) {
            left = left.child(MenuDivider);
        }
        for (key, label) in extra {
            if !f.fields.contains_key(key) {
                continue;
            }
            let options = if key == "rounds" {
                (1..=10).map(|n| n.to_string()).collect()
            } else {
                f.targets.clone()
            };
            let change = self.change.clone();
            left = left.child(FormGroup::new().label(label).child(SelectField::new(
                field_id(key),
                value(key),
                options,
                move |v, typed, window, cx| change(key, v, typed, window, cx),
            )));
        }
        let brief = value("brief");
        let comparison = window.use_keyed_state(field_id("comparison"), cx, |_, _| false);
        let show = *comparison.read(cx);
        let previous = f
            .previous
            .as_ref()
            .filter(|(_, before)| before != &temet_work_view::records::text_key(&brief));
        let marker = previous.map(|(n, _)| {
            let comparison = comparison.clone();
            let compare = self.compare.clone();
            Button::new(field_id("since"))
                .text(format!("since run {n}"))
                .size(Size::Small)
                .variant(Variant::Minimal)
                .on_click(move |_, window, cx| {
                    if !*comparison.read(cx)
                        && let Some(compare) = &compare
                    {
                        compare(window, cx);
                    }
                    comparison.update(cx, |v, cx| {
                        *v = !*v;
                        cx.notify();
                    })
                })
        });
        let typed = window.use_keyed_state(field_id("brief-typed"), cx, |_, _| Typed::default());
        typed.update(cx, |typed, _| typed.read(&brief));
        let put_back = {
            let (change, typed) = (self.change.clone(), typed.clone());
            move |window: &mut Window, cx: &mut App| {
                let Some(before) = typed.update(cx, |typed, _| typed.put_back()) else {
                    return false;
                };
                change("brief", &before, false, window, cx);
                true
            }
        };
        let undo = typed.read(cx).changed().then(|| {
            let put_back = put_back.clone();
            Button::new(field_id("brief-undo"))
                .text("Undo")
                .tooltip("The brief as it was when you opened this stage (Esc)")
                .size(Size::Small)
                .variant(Variant::Minimal)
                .on_click(move |_, window, cx| {
                    put_back(window, cx);
                })
        });
        let change = self.change.clone();
        let area = TextArea::new(field_id("brief"))
            .value(brief)
            .fill(true)
            .auto_resize(true)
            .on_change(move |v, window, cx| {
                typed.update(cx, |typed, _| typed.now = v.to_string());
                change("brief", v, true, window, cx);
            });
        let area = div()
            .capture_key_down(move |event, window, cx| {
                if event.keystroke.key == "escape" && !stack::took(cx) && put_back(window, cx) {
                    cx.stop_propagation();
                }
            })
            .child(area);
        let mut right = div().flex().flex_col().min_w_0().flex_1().child(
            div()
                .flex()
                .items_center()
                .gap(space::s2(cx))
                .min_h(px(24.))
                .child(Text::new(TextRole::Label).child("Brief"))
                .children(marker)
                .children(undo),
        );
        if show && let Some((n, _)) = previous {
            let before = FormGroup::new().label(format!("run {n}")).child(
                TextArea::new(field_id("before"))
                    .value(
                        f.previous_text
                            .clone()
                            .unwrap_or_else(|| "Loading brief…".into()),
                    )
                    .fill(true)
                    .auto_resize(true)
                    .disabled(true),
            );
            right = right.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(space::s3(cx))
                    .child(div().min_w_0().flex_1().child(before))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(FormGroup::new().label("now").child(area)),
                    ),
            );
        } else {
            right = right.child(area);
        }
        div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(space::s4(cx))
            .p(space::s3(cx))
            .child(div().w(px(340.)).max_w_full().flex_grow(1.).child(left))
            .child(div().w(px(300.)).min_w_0().flex_grow(100.).child(right))
    }
}
