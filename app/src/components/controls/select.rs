use crate::components::controls::button::{Button, Variant};
use crate::components::labels::icon::IconName;
use crate::components::overlays::{
    menu::Menu,
    menu_item::MenuItem,
    popover::{Placement, Popover},
};
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use std::rc::Rc;

type Pick = Rc<dyn Fn(Option<String>, &mut App)>;

#[derive(IntoElement)]
pub struct Select {
    pub id: SharedString,
    pub empty: SharedString,
    pub selected: Option<String>,
    pub options: Vec<String>,
    pub pick: Pick,
}

impl RenderOnce for Select {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| false);
        let open = *state.read(cx);
        let menu = Menu::new().children(
            std::iter::once(None)
                .chain(self.options.into_iter().map(Some))
                .enumerate()
                .map(|(i, value)| {
                    let state = state.clone();
                    let pick = self.pick.clone();
                    let mut row = MenuItem::new(
                        format!("{}-choice-{i}", self.id),
                        value.clone().unwrap_or_else(|| self.empty.to_string()),
                    );
                    if value == self.selected {
                        row = row.icon(IconName::Tick);
                    }
                    row.on_click(move |_, _, cx| {
                        state.update(cx, |s, cx| {
                            *s = false;
                            cx.notify();
                        });
                        pick(value.clone(), cx);
                    })
                }),
        );
        Popover::new(SharedString::from(format!("{}-menu", self.id)))
            .placement(Placement::BottomEnd)
            .is_open(open)
            .on_interaction(move |open, _, cx| {
                state.update(cx, |s, cx| {
                    *s = open;
                    cx.notify();
                })
            })
            .child(
                Button::new(self.id.clone())
                    .variant(Variant::Outlined)
                    .disclosure(true)
                    .text(self.selected.map(SharedString::from).unwrap_or(self.empty)),
            )
            .content(
                div()
                    .id(SharedString::from(format!("{}-options", self.id)))
                    .max_h(px(260.))
                    .overflow_y_scroll()
                    .child(menu),
            )
    }
}
