//! AgentRow in its dense form, drawn under GPUI's test support with the window's faces and no
//! window: which columns a row draws with every field set, with no reading and with no known
//! window, which columns it keeps as it narrows, its shared-folder mark, and the Project page's
//! Agents view drawn from the core's view fixture. Run with
//! `cargo test --features shots --test agent_rows`.

use std::path::Path;
use std::sync::Arc;

use gpui::{
    AppContext, IntoElement, ParentElement, Styled, TestAppContext, TestDispatcher,
    VisualTestContext, div, px,
};
use gpui_component::Root;
use temet_work_app::components::labels::status_tag::Status;
use temet_work_app::components::nav::agent_row::{
    AgentRow, ContextFill, Minute, SharedFolder, Used,
};
use temet_work_app::pages::project::Project;
use temet_work_app::{assets, theme, view_map};
use temet_work_core::View;

const FIXTURE: &str = include_str!("../../crates/core/tests/fixtures/view.json");
/// A minute after the fixture's view was taken.
const NOW: u64 = 1_795_002_100_000;

fn test_cx() -> &'static mut TestAppContext {
    let text = Arc::new(gpui_wgpu::CosmicTextSystem::new("Archivo"));
    // The app context outlives the test's window, as the window's own context does.
    let cx: &'static mut TestAppContext = Box::leak(Box::new(
        TestAppContext::build_with_text_system(TestDispatcher::new(0), None, text),
    ));
    cx.update(|cx| {
        gpui_component::init(cx);
        cx.text_system()
            .add_fonts(assets::faces())
            .expect("the faces load");
        theme::apply(cx, "dark").expect("the dark theme");
    });
    cx
}

/// One frame, after the work the last frame started.
fn draw(vcx: &mut VisualTestContext) {
    vcx.run_until_parked();
    vcx.update(|window, cx| window.draw(cx).clear(cx));
}

/// What a row draws for each field: which agent, and which of its fields are set.
#[derive(Clone, Copy)]
enum Fields {
    /// Every field, with a cost and a known window.
    All,
    /// Nothing read from its session: no context, usage or series.
    NoReading,
    /// A context whose window is not known.
    NoWindow,
}

fn row(id: &str, fields: Fields, shared: usize) -> AgentRow {
    let mut series = vec![None; 12];
    series.extend([Some(Minute::Idle)]);
    series.extend(vec![Some(Minute::Working); 17]);
    let row = AgentRow::dense(id.to_string(), id.to_string(), Status::Running)
        .on(Some("watch#3".into()))
        .model(Some("anthill".into()))
        .since(Some("14m".into()))
        .activity(Some("winding the clock".into()))
        .shared(Some(SharedFolder {
            folder: "yard-1".into(),
            agents: shared,
        }));
    match fields {
        Fields::All => row
            .context(Some(ContextFill {
                tokens: 84_000,
                window: Some(200_000),
            }))
            .usage(Some(Used {
                tokens: 2_900_000,
                cost_cents: Some(1234),
            }))
            .series(series),
        Fields::NoReading => row,
        Fields::NoWindow => row
            .context(Some(ContextFill {
                tokens: 20_500,
                window: None,
            }))
            .usage(Some(Used {
                tokens: 41_000,
                cost_cents: None,
            }))
            .series(series),
    }
}

/// A list `width` wide holding one row.
struct Rows {
    width: f32,
    rows: Vec<(&'static str, Fields, usize)>,
}

impl gpui::Render for Rows {
    fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        div().w(px(self.width)).children(
            self.rows
                .iter()
                .map(|(id, fields, shared)| row(id, *fields, *shared)),
        )
    }
}

fn open(width: f32, rows: Vec<(&'static str, Fields, usize)>) -> &'static mut VisualTestContext {
    let cx = test_cx();
    let (_, vcx) = cx.add_window_view(move |window, cx| {
        let view = cx.new(|_| Rows { width, rows });
        Root::new(view, window, cx)
    });
    // The row measures its width in the first frame and draws to it in the next.
    draw(vcx);
    draw(vcx);
    vcx
}

fn drawn(vcx: &mut VisualTestContext, selector: &str) -> bool {
    vcx.debug_bounds(Box::leak(selector.to_string().into_boxed_str()))
        .is_some()
}

/// Which of `columns` the row of `id` draws.
fn columns_of(vcx: &mut VisualTestContext, id: &str, columns: &[&str]) -> Vec<String> {
    columns
        .iter()
        .filter(|c| drawn(vcx, &format!("agent-{c}-{id}")))
        .map(|c| c.to_string())
        .collect()
}

const EVERY: [&str; 12] = [
    "row", "name", "shared", "model", "state", "since", "activity", "context", "gauge", "percent",
    "usage", "series",
];

#[test]
fn a_row_with_every_field_set_draws_each_column() {
    let vcx = open(1400., vec![("author-2", Fields::All, 2)]);
    assert_eq!(columns_of(vcx, "author-2", &EVERY), EVERY);
}

#[test]
fn as_the_row_narrows_the_series_drops_then_the_gauge_then_usage() {
    let stay = ["name", "model", "state", "since", "activity"];
    let dropping = ["context", "usage", "series"];
    let at = |width: f32| {
        let vcx = open(width, vec![("author-2", Fields::All, 2)]);
        assert_eq!(columns_of(vcx, "author-2", &stay), stay, "at {width} px");
        columns_of(vcx, "author-2", &dropping)
    };
    assert_eq!(at(1100.), ["context", "usage", "series"]);
    assert_eq!(at(900.), ["context", "usage"], "the series drops first");
    assert_eq!(at(760.), ["usage"], "then the gauge");
    assert!(at(600.).is_empty(), "then usage");
}

#[test]
fn an_agent_with_no_reading_draws_empty_context_and_usage_cells() {
    let vcx = open(
        1400.,
        vec![
            ("author-2", Fields::All, 2),
            ("reviewer-3", Fields::NoReading, 1),
        ],
    );
    assert_eq!(
        columns_of(vcx, "reviewer-3", &["context", "usage", "series"]),
        Vec::<String>::new(),
        "no 0 and no guess"
    );
    // The cells keep their width, so the next columns line up with a row that has a reading.
    let full = vcx.debug_bounds("agent-row-author-2").expect("a row");
    let empty = vcx.debug_bounds("agent-row-reviewer-3").expect("a row");
    assert_eq!(full.size.width, empty.size.width);
    let activity = |vcx: &mut VisualTestContext, id: &'static str| {
        vcx.debug_bounds(id).expect("an activity").left()
    };
    assert_eq!(
        activity(vcx, "agent-activity-author-2"),
        activity(vcx, "agent-activity-reviewer-3")
    );
}

#[test]
fn a_window_not_known_shows_the_tokens_with_no_gauge_or_percentage() {
    let vcx = open(1400., vec![("reviewer-3", Fields::NoWindow, 1)]);
    assert_eq!(
        columns_of(vcx, "reviewer-3", &["context", "gauge", "percent", "usage"]),
        ["context", "usage"]
    );
}

#[test]
fn the_shared_mark_shows_from_two_live_agents_in_a_folder() {
    let vcx = open(
        1400.,
        vec![("author-2", Fields::All, 2), ("author-4", Fields::All, 1)],
    );
    assert!(drawn(vcx, "agent-shared-author-2"));
    assert!(!drawn(vcx, "agent-shared-author-4"), "alone in its folder");
}

#[test]
fn picking_agents_draws_one_row_per_live_agent_of_the_project() {
    let mut view: View = serde_json::from_str(FIXTURE).expect("the view parses");
    // The window shows the first project, so the fixture's second is the only one.
    view.projects.retain(|p| p.id.0 == "watch");
    let cx = test_cx();
    let (page, vcx) = cx.add_window_view(move |window, cx| {
        let page = cx.new(|_| {
            let mut page = Project::blank(None);
            let path = Path::new("/run/user/1000/temet-work.sock");
            view_map::show(&mut page, Some(&view), None, path, NOW);
            page.close();
            page
        });
        Root::new(page, window, cx)
    });
    let _ = page;
    draw(vcx);
    let row = |vcx: &mut VisualTestContext, id: &str| drawn(vcx, &format!("agent-row-{id}"));
    assert!(!row(vcx, "author-2"), "not on the list");
    let option = vcx.debug_bounds("option-agents").expect("Agents in View");
    vcx.simulate_click(option.center(), gpui::Modifiers::none());
    draw(vcx);
    draw(vcx);
    let live = ["author-2", "author-4", "refiner-1", "reviewer-3"];
    for id in live {
        assert!(row(vcx, id), "{id} has a row");
    }
    assert!(!row(vcx, "author-5"), "an ended agent has none");
    assert!(drawn(vcx, "agent-shared-author-2") && drawn(vcx, "agent-shared-author-4"));
    assert!(!drawn(vcx, "agent-shared-reviewer-3"), "no folder");
}
