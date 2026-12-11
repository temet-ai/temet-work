//! The moving marks on the Project page, drawn under GPUI's test support with a fixed clock: a
//! tick re-renders the marks at work, asks for no frame when nothing moves, and the page is
//! rendered once a frame at most. Run with `cargo test --features shots --test marks`.

use std::sync::Arc;

use gpui::{AppContext, Entity, TestAppContext, TestDispatcher, VisualTestContext};
use gpui_component::Root;
use temet_work_app::components::motion::clock::Clock;
use temet_work_app::components::motion::marks;
use temet_work_app::pages::project::{self, Project};
use temet_work_app::{assets, sample, theme};

fn page() -> (Entity<Project>, &'static mut VisualTestContext) {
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
        cx.set_global(Clock::Fixed(1_000));
    });
    let page = cx.new(|_| Project::new(sample::running_view(), sample::selected()));
    let root = page.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    (page, vcx)
}

fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

/// One tick of the clock: the frame the marks asked for, which the test app draws as the update
/// that runs their callbacks ends. Returns the frames that were asked for, and the marks and page
/// renders that frame made.
fn tick(vcx: &mut VisualTestContext, now: u64) -> (usize, usize, usize) {
    vcx.update(|_, cx| cx.set_global(Clock::Fixed(now)));
    let (marks_before, page_before) = (marks::renders(), project::renders());
    let asked = vcx.update(|window, cx| window.simulate_next_frame(cx));
    vcx.run_until_parked();
    (
        asked,
        marks::renders() - marks_before,
        project::renders() - page_before,
    )
}

#[test]
fn a_tick_renders_the_marks_at_work_and_reduced_motion_asks_for_none_of_their_frames() {
    let (_page, vcx) = page();
    draw(vcx);
    let (asked, first, _) = tick(vcx, 1_016);
    assert!(
        asked > 0 && first > 0,
        "{asked} frames asked, {first} marks rendered"
    );
    let mut moving = asked;
    for now in [1_032, 1_048] {
        let (asked, drawn, page) = tick(vcx, now);
        assert_eq!(drawn, first, "each tick renders every mark at work once");
        assert!(page <= 1, "a tick renders the page {page} times");
        moving = asked;
    }
    vcx.update(|_, cx| cx.set_reduce_motion(true));
    draw(vcx);
    tick(vcx, 1_064);
    let (still, ..) = tick(vcx, 1_080);
    assert!(
        moving >= still + first,
        "{moving} frames asked while moving, {still} under reduced motion, {first} marks at work"
    );
    assert!(
        still < moving / 2,
        "{still} frames asked under reduced motion"
    );
}

#[test]
fn pane_cards_slide_in_order_on_the_shared_clock_and_stop_when_built() {
    use temet_work_app::components::motion::grow;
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
        cx.set_global(Clock::Fixed(1_000));
    });
    let page = cx.new(|_| {
        let mut page = Project::new(
            sample::pane_project_view(),
            Some("ankh-morpork/watch#12".into()),
        );
        page.set_reader(|command, _| gpui::Task::ready(sample::stages_answer(&command)));
        page.set_sender(|command, _| gpui::Task::ready(sample::pane_answer(&command)));
        page
    });
    let root = page.clone();
    let (_, vcx) = cx.add_window_view(move |window, cx| Root::new(root, window, cx));
    draw(vcx);
    draw(vcx);
    vcx.update(|window, cx| {
        cx.set_global(Clock::Fixed(1_040));
        let before = grow::asked();
        let steps: Vec<_> = (0..10).map(|n| grow::built(1_000, n, window, cx)).collect();
        assert!(steps[0] > steps[1] && steps[1] > steps[2]);
        assert_eq!(steps[2..], [0.; 8]);
        assert_eq!(grow::asked() - before, 10);
    });
    let before = grow::asked();
    let mut building = Vec::new();
    for now in [1_016, 1_100, 1_200, 1_300] {
        tick(vcx, now);
        building.push(grow::asked());
    }
    assert!(
        building.windows(2).all(|w| w[1] > w[0]) && building[0] > before,
        "each tick while the rows build up asks for a frame: {before} then {building:?}"
    );
    tick(vcx, 2_000);
    let built = grow::asked();
    for now in [2_016, 2_032, 3_000] {
        tick(vcx, now);
    }
    assert_eq!(grow::asked(), built, "no frame once the rows are built");
}
