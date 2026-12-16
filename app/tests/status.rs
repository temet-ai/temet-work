#[path = "support/status_page.rs"]
mod status_page;

use gpui::{AppContext, Modifiers, Task};
use status_page::*;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;
use temet_work_app::components::motion::clock::{BEAT_MS, Clock};
use temet_work_app::components::motion::lights::{Colour, Eyes, Light, eyes, freshness, rack};
use temet_work_app::daemon::Watch;
use temet_work_app::pages::project::ViewMode;
use temet_work_app::sample;
use temet_work_view::Command;
use temet_work_view::ids::ProjectId;

#[test]
fn the_watch_drives_the_lights_and_only_busy_lights_wake_on_the_beat() {
    let mut state = Watch {
        reading: true,
        ..Watch::default()
    };
    assert_eq!(freshness(state, NOW), Light::Reading);
    let first = rack(Light::Reading, 0);
    assert_ne!(first, rack(Light::Reading, 1));
    assert!(first.contains(&(Colour::Green, 0.15)));
    assert_eq!(
        [0, 1, 2, 3].map(|beat| eyes(Light::Reading, beat)),
        [Eyes::Open(0), Eyes::Open(-2), Eyes::Shut, Eyes::Open(2)]
    );
    state.reading = false;
    state.last_read_ms = Some(NOW);
    assert_eq!(freshness(state, NOW + 1199), Light::Reading);
    assert_eq!(
        rack(freshness(state, NOW + 1200), 4),
        [(Colour::Green, 1.); 6]
    );
    state.failed_ms = Some(NOW + 100);
    assert_eq!(rack(freshness(state, NOW + 100), 1), [(Colour::Red, 1.); 6]);

    for reduced in [false, true] {
        let mut view = fixture();
        sample::status(&mut view, NOW, false);
        view.projects[0].tracker.as_mut().unwrap().reading = true;
        let (page, cx, notified) = page(&view, ViewMode::Board, reduced);
        let start = NOW - NOW % BEAT_MS;
        cx.update(|_, cx| cx.set_global(Clock::Fixed(start)));
        let watch = cx.new(|_| Watch {
            last_read_ms: Some(start),
            ..Watch::default()
        });
        let sent = Rc::new(RefCell::new(Vec::new()));
        let calls = sent.clone();
        page.update(cx, |p, cx| {
            p.set_watch(watch);
            p.set_sender(move |command, _| {
                calls.borrow_mut().push(command);
                Task::ready(Err("tracker unavailable".into()))
            });
            p.apply(cx);
        });
        for _ in 0..4 {
            draw(cx);
        }
        cx.run_until_parked();
        let before = counts(&page, cx);
        let initial = cx.read_entity(&page, |p, cx| p.lights_renders(cx));
        notified.set(0);
        let executor = cx.update(|_, cx| cx.background_executor().clone());
        for beat in 1..=4 {
            cx.update(|_, cx| cx.set_global(Clock::Fixed(start + beat * BEAT_MS)));
            executor.advance_clock(Duration::from_millis(BEAT_MS));
            cx.run_until_parked();
            let renders = cx.read_entity(&page, |p, cx| p.lights_renders(cx)) - initial;
            assert_eq!(
                renders,
                if reduced { 0 } else { beat as usize },
                "reduced {reduced}, beat {beat}"
            );
        }
        let after = counts(&page, cx);
        let mut changed = drawn(&before, &after);
        changed.remove("status");
        assert!(changed.is_empty(), "page parts drawn {changed:?}");
        assert_eq!(notified.get(), 0);
        assert!(after.iter().all(|(id, c)| c.changes == before[id].changes));
        let button = cx.debug_bounds("read-tracker").expect("tracker");
        cx.simulate_click(button.center(), Modifiers::none());
        cx.run_until_parked();
        assert_eq!(
            *sent.borrow(),
            [Command::ReadTracker {
                project: ProjectId::new("watch")
            }]
        );
        assert_eq!(
            cx.read_entity(&page, |p, _| p.toast_intent()),
            Some(temet_work_app::components::Intent::Danger)
        );
    }
}
