use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{AppContext, Entity, TestAppContext, TestDispatcher, VisualTestContext};
use gpui_component::Root;
use temet_work_app::components::motion::clock::Clock;
use temet_work_app::pages::part::Counts;
use temet_work_app::pages::project::{Project, ViewMode};
use temet_work_app::{assets, theme, view_map};
use temet_work_core::View;

const FIXTURE: &str = include_str!("../../../crates/core/tests/fixtures/view.json");
/// A minute after the fixture's view was taken.
pub const NOW: u64 = 1_795_002_100_000;
pub const SOCKET: &str = "/run/user/1000/temet-work.sock";

/// The fixture's view of the project watch.
pub fn fixture() -> View {
    let mut view: View = serde_json::from_str(FIXTURE).expect("the view parses");
    view.projects.retain(|p| p.id.0 == "watch");
    view
}

/// The page showing `view` in `mode` with the pane closed, drawn until it is still, and a count
/// of the notifications the page itself gets.
pub fn page(
    view: &View,
    mode: ViewMode,
    reduced: bool,
) -> (
    Entity<Project>,
    &'static mut VisualTestContext,
    Rc<Cell<usize>>,
) {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
        cx.set_global(Clock::Fixed(NOW));
        cx.set_reduce_motion(reduced);
    });
    let view = view.clone();
    let page = cx.new(|_| {
        let mut page = Project::blank(None);
        view_map::show(&mut page, Some(&view), None, Path::new(SOCKET), NOW);
        page.close();
        page.set_mode(mode);
        page
    });
    let notified = Rc::new(Cell::new(0));
    let count = notified.clone();
    cx.update(|cx| {
        cx.observe(&page, move |_, _| count.set(count.get() + 1))
            .detach()
    });
    let root = page.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    for _ in 0..4 {
        draw(vcx);
    }
    (page, vcx, notified)
}

pub fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

pub fn counts(page: &Entity<Project>, vcx: &mut VisualTestContext) -> BTreeMap<String, Counts> {
    vcx.read_entity(page, |p, cx| p.part_counts(cx))
}

/// The parts drawn from their cache that were drawn again between `before` and `after`. The
/// parts that hold others (nav, board, panels) and the pane are drawn in every frame of the page.
pub fn drawn(
    before: &BTreeMap<String, Counts>,
    after: &BTreeMap<String, Counts>,
) -> BTreeSet<String> {
    let every = |id: &str| ["nav", "board", "pane"].contains(&id) || id.starts_with("panel:");
    after
        .iter()
        .filter(|(id, c)| !every(id) && before.get(*id).is_none_or(|b| b.renders < c.renders))
        .map(|(id, _)| id.clone())
        .collect()
}
