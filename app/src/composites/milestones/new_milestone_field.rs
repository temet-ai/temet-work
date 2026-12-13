use crate::components::controls::InputGroup;
use gpui::{App, IntoElement, RenderOnce, SharedString, Window};
use std::rc::Rc;

type Finish = Rc<dyn Fn(Option<SharedString>, &mut App)>;

#[derive(IntoElement)]
pub struct NewMilestoneField {
    pub finish: Finish,
}

impl RenderOnce for NewMilestoneField {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let cancel = self.finish.clone();
        InputGroup::new("milestone-title")
            .autofocus()
            .placeholder("Milestone title")
            .on_escape(move |_, cx| cancel(None, cx))
            .on_enter(move |title, _, cx| (self.finish)(Some(title.clone()), cx))
    }
}
